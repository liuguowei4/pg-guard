//! SQL checks for the workbench. Enforce read-only mode on the server too:
//! syntax alone cannot establish the effects of user-defined functions.
use serde::Serialize;
use sqlparser::{
    ast::{
        BinaryOperator, Expr, ObjectName, Query, SetExpr, Statement, TableFactor, Value, Visit,
        Visitor,
    },
    dialect::PostgreSqlDialect,
    keywords::Keyword,
    parser::Parser,
    tokenizer::{Location, Token, Tokenizer},
};
use std::ops::{ControlFlow, Range};

#[derive(Clone, Debug, Serialize)]
pub struct Warning {
    pub code: String,
    pub message: String,
    /// One-based position in the submitted batch.
    pub statement: usize,
}

pub fn inspect(sql: &str) -> Result<Vec<Warning>, String> {
    Ok(analyze(sql)?.warnings)
}

/// Only a single readable statement may run inside the read-only transaction.
/// In particular a confirmation can never authorize COMMIT, SET or a write.
pub fn check_read_only(sql: &str) -> Result<(), String> {
    let audit = analyze(sql)?;
    if audit.read_only && audit.statement == 1 {
        Ok(())
    } else {
        Err("Read-only mode allows one read query, SHOW, or EXPLAIN of a read query.".into())
    }
}

struct Audit {
    statement: usize,
    warnings: Vec<Warning>,
    read_only: bool,
}

pub(crate) fn parse_for_audit(sql: &str) -> Option<Vec<Statement>> {
    let dialect = PostgreSqlDialect {};
    let mut tokens = Tokenizer::new(&dialect, sql)
        .tokenize_with_location()
        .ok()?;
    // sqlparser 0.59 treats PostgreSQL's ONLY modifier as the target table.
    // Ignore it only in the audit tokens for UPDATE ONLY / DELETE FROM ONLY.
    // PostgreSQL still receives the original SQL, preserving inheritance semantics.
    let mut previous = (Keyword::NoKeyword, Keyword::NoKeyword);
    tokens.retain(|token| {
        let keyword = match &token.token {
            Token::Whitespace(_) => return true, // Includes comments.
            Token::Word(word) => word.keyword,   // Quoted names have NoKeyword.
            _ => Keyword::NoKeyword,
        };
        let modifier = keyword == Keyword::ONLY
            && matches!(
                previous,
                (_, Keyword::UPDATE) | (Keyword::DELETE, Keyword::FROM)
            );
        previous = (previous.1, keyword);
        !modifier
    });
    let mut parser = Parser::new(&dialect).with_tokens_with_locations(tokens);
    let statements = parser.parse_statements().ok()?;
    // parse_statements can stop at an END token inside a larger construct.
    (parser.peek_token().token == Token::EOF).then_some(statements)
}

/// Original statement text for error details, single-command Parse checks and
/// read-only EXPLAIN probes. Execute the original batch intact. Token locations
/// preserve quoting and escaping, unlike the normalized audit AST.
pub fn statement_ranges(sql: &str) -> Vec<Range<usize>> {
    let Ok(tokens) = Tokenizer::new(&PostgreSqlDialect {}, sql).tokenize_with_location() else {
        return Vec::new();
    };
    // The tokenizer counts Unicode characters, while Rust slices use bytes.
    // Walk forward once, matching its one-based line/column convention.
    let mut chars = sql
        .char_indices()
        .scan(Location::new(1, 1), |loc, (i, ch)| {
            let here = *loc;
            if ch == '\n' {
                *loc = Location::new(loc.line + 1, 1);
            } else {
                loc.column += 1;
            }
            Some((here, i, ch))
        });
    let mut sources = Vec::new();
    let mut start = 0;
    let mut nonempty = false;
    let mut depth = 0usize;
    let mut previous = Keyword::NoKeyword;
    for token in tokens {
        let keyword = match &token.token {
            Token::Whitespace(_) => continue, // Includes comments.
            Token::Word(word) => word.keyword,
            _ => Keyword::NoKeyword,
        };
        // Unquoted SQL routine bodies and inline COPY data have their own
        // delimiters. Prefer a batch-level error to showing a wrong fragment.
        if matches!(
            (previous, keyword),
            (Keyword::BEGIN, Keyword::ATOMIC) | (Keyword::FROM, Keyword::STDIN)
        ) {
            return Vec::new();
        }
        previous = keyword;
        match token.token {
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.saturating_sub(1),
            Token::SemiColon if depth == 0 => {
                let Some((_, i, ';')) = chars.find(|(at, _, _)| *at == token.span.start) else {
                    return Vec::new();
                };
                if nonempty {
                    sources.push(start..i + 1);
                }
                start = i + 1;
                nonempty = false;
                continue;
            }
            _ => {}
        }
        nonempty = true;
    }
    if nonempty {
        sources.push(start..sql.len());
    }
    sources
}

/// Display hints only. PostgreSQL's completion messages define result boundaries.
/// Never split on semicolons or guess a command for an unrecognized batch.
pub fn statement_commands(sql: &str) -> Vec<Option<&'static str>> {
    fn command(statement: &Statement) -> Option<&'static str> {
        use Statement::*;
        Some(match statement {
            Query(query) => match query.body.as_ref() {
                SetExpr::Insert(s)
                | SetExpr::Update(s)
                | SetExpr::Delete(s)
                | SetExpr::Merge(s) => return command(s),
                SetExpr::Values(_) => "VALUES",
                SetExpr::Table(_) => "TABLE",
                _ => "SELECT",
            },
            Insert(_) => "INSERT",
            Update { .. } => "UPDATE",
            Delete(_) => "DELETE",
            Merge { .. } => "MERGE",
            Explain { .. } => "EXPLAIN",
            ShowVariable { .. } => "SHOW",
            Set(_) => "SET",
            CreateTable(_) | CreateIndex(_) | CreateView { .. } => "CREATE",
            AlterTable { .. } => "ALTER",
            Truncate { .. } => "TRUNCATE",
            Drop { .. } => "DROP",
            StartTransaction { .. } => "BEGIN",
            Commit { .. } => "COMMIT",
            Rollback { .. } => "ROLLBACK",
            Call(_) => "CALL",
            _ => return None,
        })
    }
    parse_for_audit(sql)
        .map(|statements| statements.iter().map(command).collect())
        .unwrap_or_default()
}

fn analyze(sql: &str) -> Result<Audit, String> {
    let mut audit = Audit {
        statement: 1,
        warnings: Vec::new(),
        read_only: true,
    };
    let Some(statements) = parse_for_audit(sql) else {
        // Unsupported PostgreSQL syntax must never get a silent pass.
        // Parser errors may contain literals, so do not forward the error text.
        audit.warn(
            "UNPARSED_SQL",
            "Could not verify this SQL batch. Review all statements.",
        );
        return Ok(audit);
    };
    if statements.is_empty() {
        return Err("Enter a SQL statement.".into());
    }
    // Each Run gets its own session. An open transaction would be rolled back
    // on disconnect even though each statement reported success.
    let mut in_transaction = false;
    for (index, statement) in statements.iter().enumerate() {
        match statement {
            Statement::StartTransaction { .. } => in_transaction = true,
            Statement::Commit { chain, .. }
            | Statement::Rollback {
                chain,
                savepoint: None,
            } => {
                in_transaction = *chain;
            }
            _ => {}
        }
        audit.statement = index + 1;
        let _ = statement.visit(&mut audit);
    }
    if in_transaction {
        return Err("Complete the transaction with COMMIT or ROLLBACK in this batch. Each Run uses a new session.".into());
    }
    Ok(audit)
}

impl Audit {
    fn warn(&mut self, code: &str, message: &str) {
        self.read_only = false;
        self.warnings.push(Warning {
            code: code.into(),
            message: message.into(),
            statement: self.statement,
        });
    }

    fn check_function(&mut self, name: &ObjectName) {
        let Some(id) = name.0.last().and_then(|part| part.as_ident()) else {
            return;
        };
        let function = id.value.to_ascii_lowercase();
        if matches!(
            function.as_str(),
            "set_config"
                | "setval"
                | "nextval"
                | "pg_terminate_backend"
                | "pg_cancel_backend"
                | "pg_reload_conf"
                | "pg_notify"
                | "pg_switch_wal"
        ) || function.starts_with("dblink")
            || function.starts_with("pg_advisory_")
            || function.starts_with("pg_try_advisory_")
        {
            self.warn(
                "SIDE_EFFECT",
                "This function can change database or session state.",
            );
        }
    }
}

fn selects_into(body: &SetExpr) -> bool {
    match body {
        SetExpr::Select(select) => select.into.is_some(),
        SetExpr::SetOperation { left, right, .. } => selects_into(left) || selects_into(right),
        _ => false, // Parenthesized queries are visited separately.
    }
}

// Catch common unfinished filters without attempting to evaluate arbitrary SQL.
fn always_true(expr: &Expr) -> bool {
    match expr {
        Expr::Nested(inner) => always_true(inner),
        Expr::Value(v) => matches!(v.value, Value::Boolean(true)),
        Expr::BinaryOp {
            left,
            op: BinaryOperator::Eq,
            right,
        } => {
            matches!((&**left, &**right), (Expr::Value(a), Expr::Value(b))
                if matches!(a.value, Value::Number(..)) && a.value == b.value)
        }
        Expr::BinaryOp {
            left,
            op: BinaryOperator::Or,
            right,
        } => always_true(left) || always_true(right),
        _ => false,
    }
}

impl Visitor for Audit {
    type Break = ();

    // Also invoked for statements nested in EXPLAIN, PREPARE and writable CTEs.
    fn pre_visit_statement(&mut self, stmt: &Statement) -> ControlFlow<()> {
        use Statement::*;
        match stmt {
            Query(_) | ShowVariable { .. } | Explain { .. } => {}
            Update {
                selection: None, ..
            } => self.warn("UPDATE_WITHOUT_WHERE", "UPDATE has no WHERE clause."),
            Delete(delete) if delete.selection.is_none() => {
                self.warn("DELETE_WITHOUT_WHERE", "DELETE has no WHERE clause.")
            }
            Update {
                selection: Some(expr),
                ..
            }
            | Delete(sqlparser::ast::Delete {
                selection: Some(expr),
                ..
            }) if always_true(expr) => {
                self.warn("UNCONDITIONAL_WHERE", "The WHERE clause matches every row.")
            }
            Truncate { .. } => self.warn("TRUNCATE", "TRUNCATE removes all rows."),
            Drop { .. }
            | DropFunction { .. }
            | DropDomain(_)
            | DropProcedure { .. }
            | DropSecret { .. }
            | DropPolicy { .. }
            | DropConnector { .. }
            | DropExtension { .. }
            | DropTrigger(_) => self.warn("DROP", "DROP removes database objects."),
            AlterTable { .. } => {
                self.warn("ALTER_TABLE", "ALTER TABLE changes a table definition.")
            }
            Call(_) | Execute { .. } => self.warn(
                "INDIRECT_SQL",
                "The SQL executed by this command cannot be verified.",
            ),
            Merge { .. } => self.warn("MERGE", "MERGE may modify or delete multiple rows."),
            Copy { .. } => self.warn("COPY", "COPY may transfer data outside this connection."),
            _ => self.read_only = false,
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if !query.locks.is_empty() || selects_into(&query.body) {
            self.read_only = false;
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        if let Expr::Function(function) = expr {
            self.check_function(&function.name);
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, table: &TableFactor) -> ControlFlow<()> {
        match table {
            TableFactor::Table {
                name,
                args: Some(_),
                ..
            }
            | TableFactor::Function { name, .. } => self.check_function(name),
            _ => {}
        }
        ControlFlow::Continue(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statement_sources(sql: &str) -> Vec<&str> {
        statement_ranges(sql)
            .into_iter()
            .map(|range| sql[range].trim())
            .collect()
    }

    #[test]
    fn sources_preserve_submitted_text_and_skip_empty_statements() {
        let first = r#"uPdAtE ONLY "public"."ord;ers" SET status='a'';b' WHERE id=1019;"#;
        let second = "/* ; */ UPDATE ONLY public.orders\r\nSET status='已支付🧾' WHERE id=1022;";
        let third = "EXPLAIN DELETE FROM public.orders;";
        let sql = format!(" ; -- ;\r\n; {first}  {second};;\r\n {third} -- trailing ;");
        assert_eq!(statement_sources(&sql), [first, second, third]);
        assert_eq!(statement_commands(&sql).len(), 3);
    }

    #[test]
    fn sources_handle_bodies_and_lexically_complete_syntax_errors() {
        let body = "DO $fn$ BEGIN PERFORM 1; PERFORM 2; END; $fn$;";
        let select = "SELECT $$one;two$$, E'it\\'s;fine', 1 /* outer /* ; */ ; */;";
        let sql = format!("{body}\n{select}   SELECT FROM   ");
        assert_eq!(statement_sources(&sql), [body, select, "SELECT FROM"]);
        assert!(statement_sources("SELECT 1; SELECT 'unterminated;").is_empty());
        assert!(statement_sources(
            "CREATE FUNCTION f() RETURNS int LANGUAGE SQL BEGIN /* ; */ ATOMIC SELECT 1; END;"
        )
        .is_empty());
    }

    #[test]
    fn labels_only_top_level_statements() {
        let sql = "UPDATE ONLY public.t SET v='a;b' WHERE id=1; -- ;\n\
                   WITH x AS (SELECT 1) UPDATE public.t SET v='b' WHERE id=2;\
                   EXPLAIN UPDATE public.t SET v='a'; SELECT $$one;two$$;";
        assert_eq!(
            statement_commands(sql),
            ["UPDATE", "UPDATE", "EXPLAIN", "SELECT"].map(Some)
        );
        assert!(statement_commands("SELECT 1; UPDATE").is_empty());
    }

    #[test]
    fn requires_a_complete_transaction_per_run() {
        assert!(inspect("BEGIN; UPDATE tab SET x = 1 WHERE id=3").is_err());
        assert!(inspect("BEGIN; SELECT 1; COMMIT").unwrap().is_empty());
        assert!(inspect("BEGIN; DELETE FROM tab; ROLLBACK").is_ok());
    }

    #[test]
    fn finds_each_risk_at_its_own_statement() {
        let warnings = inspect(
            "SELECT 'DROP TABLE a;'; /* WHERE */ uPdAtE t SET x = 'where'; \
             DELETE FROM t -- WHERE false\n; DROP TABLE IF EXISTS a; TRUNCATE t;",
        )
        .unwrap();
        let codes: Vec<_> = warnings
            .iter()
            .map(|w| (w.statement, w.code.as_str()))
            .collect();
        assert_eq!(
            codes,
            [
                (2, "UPDATE_WITHOUT_WHERE"),
                (3, "DELETE_WITHOUT_WHERE"),
                (4, "DROP"),
                (5, "TRUNCATE"),
            ]
        );
    }

    #[test]
    fn inspects_nested_writes_and_only_their_own_where_clauses() {
        for (sql, code) in [
            (
                "UPDATE t SET x = (SELECT x FROM u WHERE id = 1)",
                "UPDATE_WITHOUT_WHERE",
            ),
            (
                "WITH old AS (DELETE FROM t RETURNING *) SELECT * FROM old WHERE id = 2",
                "DELETE_WITHOUT_WHERE",
            ),
            (
                "WITH q AS (SELECT 1) UPDATE t SET x = 1",
                "UPDATE_WITHOUT_WHERE",
            ),
            ("EXPLAIN ANALYZE DELETE FROM t", "DELETE_WITHOUT_WHERE"),
        ] {
            assert_eq!(inspect(sql).unwrap()[0].code, code, "{sql}");
            assert!(check_read_only(sql).is_err());
        }
    }

    #[test]
    fn ordinary_queries_and_filtered_writes_do_not_warn() {
        for sql in [
            r#"SELECT 'DELETE', "drop", $$;TRUNCATE t;$$ FROM t"#,
            "UPDATE t AS a SET x = 1 WHERE a.id = 2",
            "DELETE FROM t WHERE id IN (SELECT id FROM u)",
            "UPDATE t SET x = 1 WHERE 1 = 1 AND id = 7",
        ] {
            assert!(inspect(sql).unwrap().is_empty(), "{sql}");
        }
    }

    #[test]
    fn postgres_only_targets_still_require_a_writable_connection() {
        for sql in [
            r#"uPdAtE /* one table */ OnLy "public"."orders" AS o
               SET "status" = 'paid' WHERE o."order_id" = 1019"#,
            "DELETE -- target\n FROM /* parent */ ONLY public.orders WHERE order_id = 1022",
            r#"UPDATE "only" SET "only" = 'UPDATE ONLY' WHERE "id" = 1"#,
            "EXPLAIN UPDATE ONLY public.orders SET status = 'paid' WHERE order_id = 1",
        ] {
            assert!(inspect(sql).unwrap().is_empty(), "{sql}");
            assert!(check_read_only(sql).is_err(), "{sql}");
        }
    }

    #[test]
    fn only_does_not_mask_unfiltered_nested_or_unverified_writes() {
        for (sql, code) in [
            (
                "UPDATE /* where */ ONLY public.orders SET x = (SELECT x FROM t WHERE id=1)",
                "UPDATE_WITHOUT_WHERE",
            ),
            (
                "WITH d AS (DELETE FROM ONLY public.orders RETURNING *) SELECT * FROM d WHERE id=1",
                "DELETE_WITHOUT_WHERE",
            ),
            (
                "EXPLAIN UPDATE ONLY public.orders SET x = 1 WHERE id=2 OR TRUE",
                "UNCONDITIONAL_WHERE",
            ),
            (
                "DELETE FROM ONLY public.orders WHERE 1=1",
                "UNCONDITIONAL_WHERE",
            ),
            ("UPDATE ONLY public.orders SET x=1 WHERE", "UNPARSED_SQL"),
            (
                "UPDATE ONLY public.orders SET x=1 WHERE id=2; DO $$ BEGIN END $$",
                "UNPARSED_SQL",
            ),
        ] {
            assert_eq!(inspect(sql).unwrap()[0].code, code, "{sql}");
            assert!(check_read_only(sql).is_err(), "{sql}");
        }
    }

    #[test]
    fn catches_unfinished_filters() {
        for sql in [
            "DELETE FROM t WHERE (TRUE)",
            "UPDATE t SET x = 1 WHERE id = 2 OR 1 = 1",
        ] {
            assert_eq!(inspect(sql).unwrap()[0].code, "UNCONDITIONAL_WHERE");
        }
    }

    #[test]
    fn unverified_batches_need_confirmation_and_never_pass_read_only() {
        let sql = "DO $$ BEGIN DELETE FROM t; END $$";
        assert_eq!(inspect(sql).unwrap()[0].code, "UNPARSED_SQL");
        assert!(check_read_only(sql).is_err());
        assert!(inspect(" -- no command").is_err());
    }

    #[test]
    fn read_only_is_a_single_query_allowlist() {
        for sql in [
            "SELECT 1; COMMIT; DELETE FROM t",
            "SELECT 1; SELECT 2",
            "SET TRANSACTION READ WRITE",
            "UPDATE t SET x = 1 WHERE id = 1",
            "WITH added AS (INSERT INTO t VALUES (1) RETURNING *) SELECT * FROM added",
            "SELECT 1 INTO t",
            "SELECT * FROM t FOR UPDATE",
            "SELECT pg_catalog.set_config('transaction_read_only', 'off', false)",
            "SELECT * FROM pg_terminate_backend(1)",
        ] {
            assert!(check_read_only(sql).is_err(), "{sql}");
        }
        for sql in [
            "WITH item AS (SELECT 1) SELECT * FROM item;",
            "SHOW server_version",
            "EXPLAIN SELECT * FROM t",
            "SELECT * FROM generate_series(1, 5)",
        ] {
            assert!(check_read_only(sql).is_ok(), "{sql}");
        }
    }
}
