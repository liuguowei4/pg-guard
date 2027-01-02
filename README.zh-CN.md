<h1 align="center">
  <img src="docs/images/pg-guard-social-preview.png" width="100%" alt="PG Guard — 本地优先的 PostgreSQL 桌面客户端，支持 SQL 护栏和 Draft Diff 修改预览">
</h1>

<p align="center">
  <a href="https://github.com/liuguowei4/pg-guard/actions/workflows/regression.yml"><img src="https://github.com/liuguowei4/pg-guard/actions/workflows/regression.yml/badge.svg?branch=main" alt="Windows 回归测试" align="middle"></a>
  &nbsp; <a href="https://github.com/liuguowei4/pg-guard/actions/workflows/links.yml"><img src="https://github.com/liuguowei4/pg-guard/actions/workflows/links.yml/badge.svg?branch=main" alt="演示与下载检查" align="middle"></a>
</p>

<p align="center">
  <strong><a href="https://liuguowei4.github.io/pg-guard/zh/">中文官网</a></strong>
  &nbsp; · &nbsp; <a href="LICENSE">MIT 许可证</a>
  &nbsp; · &nbsp; <a href="README.md">English</a> / <strong>简体中文</strong>
</p>

<p align="center">
  PG Guard 是本地优先的 PostgreSQL 桌面客户端，无需云账号，不采集遥测数据。<br>
  生产连接默认只读。<a href="#sql-护栏">SQL 护栏</a>标出高危语句，<a href="#draft-diff">Draft Diff</a> 让你在提交前核对新旧值和生成的 SQL。<br>
  v0.5.0 新增<a href="#会话监控与写入影响对比">会话监控、锁阻塞链、事务风险提醒与影响行数对比</a>。<br>
  观看实录，了解如何<a href="#浏览数据库结构">浏览表结构</a>和<a href="#字段补全">自动补全 SQL 字段</a>。
</p>

<p align="center">
  <strong><a href="https://github.com/liuguowei4/pg-guard/releases/download/v0.5.0/PG-Guard-0.5.0-windows-x64.zip">下载 Windows x64 版（ZIP）</a></strong>
  &nbsp; · &nbsp; <a href="https://github.com/liuguowei4/pg-guard/releases/download/v0.5.0/PG-Guard-0.5.0-windows-x64.zip.sha256">SHA256 校验文件</a>
  &nbsp; · &nbsp; <a href="https://github.com/liuguowei4/pg-guard/releases/tag/v0.5.0">v0.5.0 预发布说明</a>
</p>

<details>
<summary>Windows 安装与校验</summary>

此预览版尚未进行代码签名，运行需要 Microsoft Edge WebView2 Runtime。下载 ZIP 和校验文件后，在下载目录中打开 PowerShell，运行以下命令。

```powershell
Get-FileHash .\PG-Guard-0.5.0-windows-x64.zip -Algorithm SHA256
```

将输出的哈希值与 `.sha256` 文件中的值进行比对，字母大小写不影响结果。确认一致后解压 ZIP，运行 `pg-guard.exe`。

</details>

## SQL 护栏

假设你只想改 **1 号商品** 的价格。`WHERE product_id = 1` 只对第一条 `SELECT` 生效。`EXPLAIN` 里的 `UPDATE` 没有 `WHERE`，更新范围涵盖所有商品。

在开启护栏的 Local 连接中点击 **Run SQL**，PG Guard 只标出**第 2 条**。核对目标连接和完整 SQL 后，点击 **Cancel**，两条语句都不会执行。

![PG Guard 拦下整批 SQL，指出第 2 条 UPDATE 缺少 WHERE，点击 Cancel 后返回编辑器](docs/images/sql-guard.gif)

<details>
<summary>查看高危 SQL 警告截图</summary>

![Windows 版 PG Guard 在 Local 连接上提示第 2 条 UPDATE 缺少 WHERE 条件](docs/images/sql-review.jpg)

</details>

**没有数据库也能试。** 把下面的示例粘贴到欢迎页，点击 **Check SQL**。离线检查与工作台使用同一套解析器，不会执行 SQL，也不会写入 History。

```sql
SELECT product_id, product_name, unit_price
FROM public.products
WHERE product_id = 1;

EXPLAIN UPDATE public.products
SET unit_price = 34.90;
```

普通的 `EXPLAIN` 只请求执行计划，护栏仍会检查其中的写入语句。请勿加上 `ANALYZE`，否则 PostgreSQL 会实际执行更新。

## Draft Diff

从 **Explorer** 打开 `public.products`。双击 1 号商品（Notebook）的 `unit_price`，将 `39.90` 改成 `34.90`，点击 **Stage change**。此时高亮的单元格只在本地暂存。点击 **Review SQL (1)**，即可核对新旧价格和将要执行的 SQL。

![暂存 Notebook 的改价，在 Draft Diff 中核对 SQL 并确认提交一行，刷新后的表格显示新价格 34.90](docs/images/draft-diff.gif)

<details>
<summary>查看暂存单元格和 SQL 预览截图</summary>

![Explorer 中已打开 public.products，改价单元格高亮，等待点击 Review SQL](docs/images/staged-edit.jpg)

![Draft Diff 显示单价从 39.90 改为 34.90，生成的 UPDATE 同时检查商品主键 1 和原价](docs/images/draft-diff.jpg)

</details>

生成的 `UPDATE` 会同时核对主键和原价。若其他人已改过价格，这条更新就无法匹配。只要任意一条更新影响的行数不等于 1，整批修改就会回滚。

- 在这个 Local 示例中，**Confirm & commit** 会在一个事务中提交所有暂存修改。同一行的多个单元格修改会合并为一条 `UPDATE`。提交后，表格自动刷新，显示新价格和 `1 row committed` 提示。
- **Back to drafts** 会保留暂存内容。再点 **Discard all** 即可放弃修改，不写入 PostgreSQL，也不新增历史记录。

## 在本地体验

1. 点击 **New connection**，填写主机、数据库和用户名，保存前可点 **Test** 测试。连接远程数据库时，建议开启 **Require TLS**，并使用受系统信任且匹配主机名的证书。
2. 选择指向空白、可丢弃测试库的 **Local** 连接，按 **Ctrl/Cmd + Enter** 执行一次下面的建表和插入语句，准备两件示例商品。
3. 刷新 **Explorer**，从 **public → Tables → products** 打开基表，按上面的 [Draft Diff 示例](#draft-diff) 试改价格。手写查询返回的结果网格只读。

```sql
CREATE TABLE public.products (
  product_id integer PRIMARY KEY,
  product_name text NOT NULL,
  unit_price numeric(10, 2) NOT NULL,
  stock integer NOT NULL
);

INSERT INTO public.products (product_id, product_name, unit_price, stock)
VALUES (1, 'Notebook', 39.90, 86), (2, 'Travel mug', 89.00, 24);
```

查询运行时可按 **Cancel** 请求取消。点击 **History** 中的记录只会将 SQL 载入编辑器。

## 浏览数据库结构

在 **Explorer** 里可以按 Schema、对象名或索引所属表过滤。点击表名或视图名查看数据。点击左侧箭头展开结构，不会读取业务行或替换当前结果。

**查看订单和商品的关联。** 保留商品表的结果网格，展开 `public.orders`，点击 `amount` 查看字段类型和可空性。切到 **Indexes** 查看索引，再到 **Constraints** 输入 `foreign`，就能看到 `orders.product_id` 引用的是 `products.product_id`。

![展开订单表，查看金额字段和索引，筛选出关联商品表的外键](docs/images/schema-explorer.gif)

[查看字段详情静态图](docs/images/schema-explorer.jpg) · [在官网放大观看](https://liuguowei4.github.io/pg-guard/zh/?demo=schema#demos)

<details>
<summary>创建演示中的订单表</summary>

先按[在本地体验](#在本地体验)的步骤创建商品表，再在同一个临时测试库中执行一次以下 SQL，刷新 **Explorer**。无需插入订单数据。

```sql
CREATE TABLE public.orders (
  order_id integer PRIMARY KEY,
  customer_name text NOT NULL,
  status text NOT NULL CHECK (status IN ('pending', 'paid', 'shipped', 'delivered', 'cancelled', 'archived')),
  amount numeric(12, 2) NOT NULL CHECK (amount >= 0),
  note text,
  product_id integer NOT NULL REFERENCES public.products(product_id),
  quantity integer NOT NULL CHECK (quantity > 0),
  ordered_at timestamp NOT NULL,
  metadata jsonb NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX orders_status_time_idx ON public.orders (status, ordered_at DESC);
CREATE INDEX orders_product_idx ON public.orders (product_id);
```

</details>

- **Columns** 显示 PostgreSQL 字段类型，用钥匙标出主键列。点击字段可查看可空性、默认值、标识列、生成表达式和注释。复合主键按定义顺序显示。
- **Indexes** 展示索引方法、唯一性和完整定义，包括表达式、包含列和部分索引的过滤条件。
- **Constraints** 展示主键、外键引用目标、唯一约束和检查条件。失效索引和未验证的约束会单独标注。

点击表名或视图名右侧的结构图标，打开完整详情。可在当前分组内搜索、复制带引号的对象名或复制定义。结构变更后点击 **Refresh structure** 刷新当前对象。元数据按需在只读事务中加载，仅缓存在内存中。刷新 Explorer 或切换连接会清空缓存。查看结构不会写入 History。

## 会话监控与写入影响对比

提交前，你可以查看哪些会话正在等当前事务释放锁，并核对每条语句实际影响的行数。以下四段 v0.5.0 实录使用本地 PostgreSQL 示例库，等待过程已加速。

[会话监控](#sessions) · [锁等待与阻塞链](#locks) · [事务风险提醒](#risk) · [影响行数对比](#comparison)

<a id="sessions"></a>

### 数据库会话监控

查询运行期间也能从连接栏打开 **Activity**。实录中，点击 **Slow ≥ 3s**，从 5 个会话中筛出 3 条运行至少 3 秒的活跃查询。输入 `Sales` 定位 **Sales report**，再打开 **Auto-refresh · 5s** 观察查询时长变化。还可以按 PID、用户或等待事件搜索，或单独筛选持续至少 60 秒的事务。

![从五个会话中筛选慢查询，搜索 Sales 定位报表会话，观察查询时长自动刷新](docs/images/session-monitor.gif)

[查看静态截图](docs/images/session-monitor.jpg) · [在官网观看](https://liuguowei4.github.io/pg-guard/zh/?demo=sessions#demos)

Activity 打开时只读取一次快照，最多显示当前数据库的 500 个其他会话。**Show SQL snippets** 默认关闭，开启后每个会话最多显示 1,024 个字符，片段可能包含敏感值。监控数据不写入 History，关闭面板即停止面板刷新。

<a id="locks"></a>

### 锁等待与阻塞链

点击 **Lock waits**，选中 **Checkout**，按 **等待方 → 阻塞方** 的方向逐个点击 **Lock chain** 中的 PID。实录中的 **Stock sync** 正在等 **Warehouse** 释放锁，同时又持有 **Checkout** 需要的锁。沿着这条链可以看到，**Warehouse** 的事务虽然空闲，锁却还没释放。

![从 Checkout 经 Stock sync 追踪到 Warehouse，定位持锁的空闲事务](docs/images/lock-chain.gif)

[查看阻塞链截图](docs/images/lock-chain.jpg) · [在官网观看](https://liuguowei4.github.io/pg-guard/zh/?demo=locks#demos)

点击 **Blockers** 可筛出正在阻塞其他会话的进程。权限、采样上限和会话变化都可能导致阻塞关系显示不完整。面板只读，不提供取消或终止其他会话的操作。

<a id="risk"></a>

### 事务风险提醒

库存更新只影响了 1 行，**Inventory sync** 却已在等待这把锁。点击 **View blocked sessions** 查看等待会话，再点 **Back to review** 返回复核。事务持续满一分钟后，提交弹窗同时显示锁等待和长事务提醒。实录中选择 **Back to results → Roll back**，再次打开 Activity，锁等待已归零。

![查看等待库存更新的会话，在提交弹窗核对阻塞和长事务提醒，回滚后确认锁等待归零](docs/images/transaction-risk.gif)

[查看风险提醒截图](docs/images/transaction-risk.jpg) · [在官网观看](https://liuguowei4.github.io/pg-guard/zh/?demo=risk#demos)

在 SQL 编辑器或 Draft Diff 复核事务时，只要复核界面可见，客户端就会通过独立连接约每 5 秒检查一次直接等待当前事务的会话。打开 Activity 不会暂停回滚倒计时。可见范围受限时，无法确认的数量会标为未知。

<a id="comparison"></a>

### 预估与实际影响行数对比

开启 SQL 护栏后，写入成功即可在 Results 展开 **Estimated / Actual / Difference**。实录中，第二条更新把 120 条订单改为 `archived`，第三条更新随即匹配到了这批订单。执行前 PostgreSQL 预估第三条只影响 **1 行**，执行时实际影响 **120 行**。界面标出 **+119** 的偏差，用户复核后选择回滚。

![展开三条 UPDATE 的明细，批次预估 122 行、实际影响 241 行，第三条多影响 119 行](docs/images/impact-comparison.gif)

[查看逐条对比截图](docs/images/impact-comparison.jpg) · [在官网观看](https://liuguowei4.github.io/pg-guard/zh/?demo=comparison#demos)

明细保留原始语句编号，同一行被两条语句更新会计两次。行数来自数据库，结果网格截断不影响统计。统计值包括执行后又回滚的改动。Draft Diff 对比预览时的去重行数与实际更新行数。

如果比预估多出至少 100 行，或多出至少 10 行且增幅达到 50%，界面会突出提示。单条写入和数据完整的批次合计均适用，原有连接阈值不变。缺少预估和只能统计部分行数时会分别标注。

## 生产护栏

| 环境 | SQL 护栏 | 只读模式 | 打开连接时的历史记录 |
| --- | --- | --- | --- |
| Local | 默认开启 | 可选 | 开启 |
| Staging | 默认开启 | 可选 | 开启 |
| Prod | 强制开启 | 保存为只读，可临时解锁 | 关闭 |

以下三段 v0.4.0 演示均使用本地 PostgreSQL 示例库，连接标记为 **Prod**。

<a id="prod-unlock"></a>

### v0.4.0 · Prod 临时写入授权

所有 Prod 连接均保存为只读，包括升级前已允许写入的连接。在工作台点击 **Read-only · Unlock**，核对目标后，可授权执行**一个批次**（**One batch**，5 分钟内有效），也可临时开启 **5、15 或 30 分钟**的写入权限。点击 **Lock now** 可提前恢复只读。授权只保存在 Rust 后端内存中，切换连接或关闭应用后失效。

![授予 5 分钟写入权限，查看倒计时，再点击 Lock now 提前恢复只读](docs/images/prod-unlock.gif)

[查看临时授权截图](docs/images/prod-unlock.jpg) · [在官网观看](https://liuguowei4.github.io/pg-guard/zh/?demo=unlock#demos)

<a id="row-thresholds"></a>

### v0.4.0 · 影响行数阈值

开启 SQL 护栏后，即使带有 `WHERE` 条件，PG Guard 也会预估 `UPDATE`、`DELETE` 和 `MERGE` 的影响行数。护栏逐条检查，并对同一批次中可用的预估值求和。两条语句修改同一行会计为两次。可在每个连接的 **SQL guard · Row thresholds** 中单独设置阈值。

| 默认阈值 | 超过阈值时的处理 |
| --- | --- |
| 10 行 | 提示影响范围，不中断执行 |
| 100 行 | 执行前要求二次确认 |
| 1,000 行 | 提交前强制事务复核 |

按触发的最高级别处理。三个阈值均为 0 至 1,000,000,000 的整数，须从小到大设置，允许相等。在 Prod 中，上述写入无法预估时也需确认。

演示中的 `UPDATE` 用 `WHERE status = 'cancelled'` 筛选订单。PostgreSQL 预估会影响 **120 行**，超过 **100 行**的二次确认阈值。点击 **Cancel** 后，120 条订单都保持原状。

![带 WHERE 的 UPDATE 预估影响 120 行，SQL 护栏在执行前要求确认](docs/images/row-thresholds.gif)

[查看阈值拦截截图](docs/images/row-thresholds.jpg) · [在官网观看](https://liuguowei4.github.io/pg-guard/zh/?demo=thresholds#demos)

Draft Diff 预览按主键分组统计行数。开启护栏时，如果行数超过最高阈值，也必须复核事务。在托管事务中，如果数据库返回的实际写入行数超过最高阈值，提交前还需勾选确认已核对行数。

<a id="prod-review"></a>

### v0.4.0 · 生产环境写操作强制事务复核

即使只更新一行，Prod 也要求复核。演示中，`RETURNING` 显示库存从 **86 降至 85**，事务仍处于 **Uncommitted** 状态。此时可以选择 **Roll back** 撤销修改，或点击 **Commit… → Confirm commit** 确认提交。

![复核 Prod 中尚未提交的库存变更，确认提交后重新查看库存为 85](docs/images/prod-review.gif)

[查看提交复核截图](docs/images/prod-review.jpg) · [在官网观看](https://liuguowei4.github.io/pg-guard/zh/?demo=review#demos)

解锁后，只有单条可识别的只读语句可免事务复核。Prod 写入（包括 **Draft Diff**）必须在事务中执行。复核时间取 **120 秒**和授权剩余时间中的较短者。授权到期时，后端会取消仍在执行的写入，或回滚待确认的事务。不支持事务复核的批次会被拒绝。

### 其他保护

- 只读模式只允许一条可识别的读取语句，先经 PostgreSQL 预检查，再在[只读事务](https://www.postgresql.org/docs/current/sql-set-transaction.html)中执行。
- 解析器逐条检查 SQL，包括 CTE 中的写入。启用护栏后，无 WHERE 的 UPDATE 和 DELETE、明显恒真的条件、DROP、TRUNCATE、ALTER TABLE 和无法解析的 SQL 都会要求复核。确认仅适用于当前连接和本次操作，五分钟内有效，只能使用一次，无法覆盖只读限制。
- **Local 和 Staging 中带过滤条件的写入仍可能直接提交，无需确认。** 动态 SQL、自定义函数、扩展、触发器和复杂条件的影响无法完全静态判断。生产环境请同时采用最小权限账号并维护备份。
- 任意 SQL 的结果、视图、无可用主键的表在网格中只读。支持编辑带单列或复合主键且没有继承子表的普通基表。主键、生成列、标识列及无写权限的列不可编辑。提交时重新检查主键、写权限和被修改单元格的原值。UPDATE 使用参数绑定，每条必须恰好影响一行，冲突时整批回滚。提交期间断线或取消结果未知时，应先核对数据库状态再重试。

### 影响行数预估与回滚

#### 执行前预估影响行数

这段 Local 实录里，`UPDATE` 少了 `WHERE` 条件，会把所有商品的库存都清零。护栏预估会影响 **6 行**。点击 **Cancel** 后重新打开商品表，6 件商品的库存都没有变化。

![护栏拦截没有 WHERE 的 UPDATE，显示预估影响 6 行，点击 Cancel 取消更新](docs/images/impact-estimate.gif)

[查看护栏弹窗截图](docs/images/impact-estimate.jpg) · [在官网观看](https://liuguowei4.github.io/pg-guard/zh/?demo=impact#demos)

在可写连接上，护栏弹窗的 **Estimated impact** 会显示每条高危语句预计影响的行数。对于 `UPDATE`、`DELETE` 和 `MERGE`，包括[普通 EXPLAIN](#sql-护栏) 中的写入，护栏会在只读事务中运行不带 `ANALYZE` 的 `EXPLAIN`。对于 `TRUNCATE` 和 `DROP TABLE`，仅当目标是一张没有子表的普通表且未指定 `CASCADE` 时，护栏才会读取系统目录统计信息。离线 **Check SQL** 只做语法解析。

统计信息可能过时，预估也可能遗漏同批前序语句、触发器和级联操作的影响。每批最多预估 16 条符合条件的语句，总时限为 3 秒。缺少统计信息、权限不足、不支持的语句或超时等情况会显示 **Estimate unavailable**，表示行数未知。即使预估为零，护栏仍会要求确认。

#### 回滚一次库存修改

在可写连接的编辑器或护栏弹窗里选择 **Run in transaction**。实录中，事务尚未提交时，`RETURNING` 显示库存为 **85**。点击 **Roll back** 后重新打开商品表，库存仍为原来的 **86**。

![1 号商品的原始库存为 86，事务内更新后返回 85，回滚并重新打开表后显示 86](docs/images/transaction-rollback.gif)

[查看未提交的查询结果截图](docs/images/transaction-rollback.jpg) · [在官网观看](https://liuguowei4.github.io/pg-guard/zh/?demo=rollback#demos)

此模式支持查询、常见写入和部分 DDL。批次中若包含不支持的语句或 `BEGIN`、`COMMIT` 等显式事务命令，PG Guard 会拒绝执行。

执行成功后，状态会显示为 **Uncommitted**。此时事务可能仍持有锁，请查看 **Results**，在倒计时结束前选择 **Roll back** 或 **Commit… → Confirm commit**。执行出错、取消执行或等待确认超时都会回滚整批 SQL。回滚无法撤销已提交的修改、序列递增或外部副作用。

**试一次回滚。** 在[本地临时测试库](#在本地体验)中先勾选 **Run in transaction**，再执行下面这条带过滤条件的更新。

```sql
UPDATE public.products SET stock = stock - 1
WHERE product_id = 1 AND stock = 86
RETURNING product_id, product_name, stock;
```

结果中库存为 `85`。点击 **Roll back**，从 **Explorer** 重新打开 `public.products`，确认库存仍为 `86`。

**在本地验证 v0.4.0 的 Prod 护栏。** 为同一个临时测试库再建一个连接，标为 **Prod**，三个阈值都设为 `0`。只读时上面的更新会被拒绝。选择 **One batch** 解锁，确认护栏警告后核对未提交的那一行。点击 **Roll back**，确认库存仍为 `86`，连接已恢复只读。

## 本地数据

SQLite 保存连接信息、分组、环境标签以及每个连接最近 100 条历史记录。Windows 路径为 `%LOCALAPPDATA%\dev.pgguard.desktop\pg-guard.sqlite3`，其他系统使用对应的本地应用数据目录。

**History** 中的会话开关同时控制 **SQL editor** 和 **Draft Diff**。符合保存条件的草稿事务最多新增一条记录，包含预览时的 SQL、耗时和成功或失败状态。预览、放弃草稿、取消查询、未通过校验的确认、手动回滚和复核超时都不会新增记录。升级前的历史统一标为 **SQL editor**。点击记录只会将 SQL 载入编辑器，若再次执行则遵循手写 SQL 的规则。

**SQL 历史为明文**，可能包含单元格的新旧值。应用会跳过超过 64 KiB 或含有常见密钥标记的 SQL，但无法识别所有敏感内容。可在 **History** 中关闭本次会话的记录或清空历史。更改连接目标、切换环境或删除连接会清除相关历史。未提交的草稿仅保存在内存中，关闭窗口后丢弃。

连接密码保存在 Windows 凭据管理器（[仅本机持久化](https://learn.microsoft.com/en-us/windows/win32/api/wincred/ns-wincred-credentialw)）、macOS 钥匙串或 Linux Secret Service 中。凭据库不可用时不会回退到明文。变更主机、端口、数据库、用户名或 TLS 设置时，必须重新输入或清除旧密码。已保存的密码不会返回前端。系统级备份和同步由操作系统管理。

## SQL 编辑器

**Ctrl/Cmd + Enter** 与工具栏按钮的执行范围一致。没有选区时，**Run SQL** 运行全文。选中文字后，**Run selection** 只提交选中的原文，即使选区只包含一条语句的一部分。只选中空白时不会执行。护栏检测、二次确认、语句编号和历史记录都以实际提交的 SQL 为准。执行前请核对选区，尤其留意 WHERE 条件是否完整。

编辑器会高亮 PostgreSQL 关键字、常用函数和类型。输入时会自动提示，也可以按 **Ctrl + Space** 唤出候选。用 **↑/↓** 选择，按 **Tab** 或点击插入，按 **Esc** 关闭。仅在主动唤出列表或用方向键选择后，按回车才会接受补全。

### 字段补全

给 `public.products` 取别名 `p`，输入 `p.` 即可看到字段名、PostgreSQL 类型和主键标记。继续输入到 `p.un`，按 **Tab** 可补成 `p."unit_price"`。下面的演示中，外层查询输入 `c.` 时，只会提示 `catalog` 这个 CTE 输出的两个别名 `item` 和 `price`。

![输入 p. 显示商品表的四个字段，按 Tab 补全 unit_price，再用 c. 查看 CTE 的两个输出别名](docs/images/column-completion.gif)

[查看补全菜单静态图](docs/images/column-completion.jpg) · [在官网放大观看](https://liuguowei4.github.io/pg-guard/zh/?demo=completion#demos)

<details>
<summary>试用演示中的 SQL</summary>

连接已创建[示例商品表](#在本地体验)的测试库，把这段 SQL 粘贴到编辑器。将筛选条件中的 `p."unit_price"` 换成 `p.`，或将最后一行的 `c."price"` 换成 `c.` 即可看到候选，无需执行查询。

```sql
WITH catalog AS (
  SELECT p.product_name AS item, p.unit_price AS price
  FROM public.products AS p
  WHERE p."unit_price" >= 30
)
SELECT c."item", c."price" FROM catalog AS c;
```

</details>

编辑器也会识别光标后方 `FROM` 和 `JOIN` 中的别名，方便回到 SELECT 列表补字段。单表查询中可以直接按 **Ctrl + Space** 查看字段候选。

CTE 和派生表按查询的输出字段提供补全。在下面的示例里，把最外层的 `*` 换成 `d.`，就能看到 `id`、`amount` 和 `double_amount`。已改名的 `order_id` 和未选出的订单字段不会出现在候选中。

```sql
WITH recent AS (
  SELECT order_id AS id, amount FROM public.orders
)
SELECT *
FROM (SELECT r.*, r.amount * 2 AS double_amount FROM recent r) AS d;
```

编辑器支持显式列名列表、带双引号的别名、`*` 和 `别名.*`，直接引用字段时会保留已知类型。建议用 `AS` 给复杂表达式命名。重名且有歧义的输出字段和无法推断名称的表达式会跳过。

编辑器与 Explorer 共享内存缓存。首次补全某张表或视图时，会从当前 PostgreSQL 连接只读获取结构信息。补全过程不会发送编辑器里的 SQL、执行查询或写入历史。结构变更后可以点击 **Refresh structure** 或刷新 Explorer。多个 Schema 有同名表时，请在表名前写明 Schema。

### 一次执行多条 SQL

执行时，PG Guard 通过一次请求将整批 SQL 发送给 PostgreSQL。**Results** 按顺序列出每条已完成语句的影响行数或返回行数，默认打开最后一条。点击列表或用上下方向键切换，即可查看各自的结果表或执行计划。CSV 和 JSON 仅复制当前结果中已加载的原始数据，保留 NULL，排除未提交的草稿。

开启历史记录后，符合保存条件的整批 SQL 最多新增一条 **SQL editor** 记录。使用 **Run in transaction** 时，提交成功后才记为成功。执行出错或 PostgreSQL 明确拒绝提交会记为失败。手动回滚、等待确认超时或提交结果未知都不新增记录。若提交时丢失响应，请先核对数据库再决定是否重试。

如果某条语句出错，**Results** 会默认选中标有 **Failed** 的条目，展示 SQL 原文和 PostgreSQL 错误。点击前面的条目仍可查看已完成的结果。影响行数反映出错前的执行情况，相关修改可能已经回滚。

未执行的语句会按原顺序列出并标为 **Skipped**。点击条目可查看 SQL 原文，以及哪条语句出错导致它被跳过。若整批 SQL 在解析阶段就出错，出错位置之前的语句也可能被跳过。无法可靠定位失败语句时，PG Guard 会显示整批错误，仅保留已确认的执行结果。

默认每次运行使用独立会话，显式事务需要在同一批 SQL 中完成。**Run in transaction** 会保留当前会话，直到提交或回滚。临时表和会话设置不能跨批次复用。

每组结果最多显示 5,000 行，整批结果共用约 8 MiB 的显示额度。超出显示上限的查询仍可能继续运行，可使用 LIMIT 限制查询量。

## 开发

准备 Node.js 22.12+、当前稳定版 Rust（文件锁需要 1.89+）以及 [Tauri v2 开发环境](https://v2.tauri.app/start/prerequisites/)。Windows 需安装 MSVC、C++ 桌面开发工作负载、Windows SDK 和 WebView2。Linux 另需 Secret Service、D-Bus 和 OpenSSL 开发库。表格编辑面向 PostgreSQL 12 及以上版本。当前以 Windows x64 为主要验证平台。

```sh
npm ci
npm run tauri dev
```

`npm run tauri build -- --no-bundle` 生成独立可执行文件，`npm run tauri build` 生成平台安装包。单独运行 `npm run dev` 只能预览前端，无法访问数据库。

### 验证

[演示与下载检查](https://github.com/liuguowei4/pg-guard/actions/workflows/links.yml)会在每次推送、发布正式版或预发布版时运行。推送时检查最近公开发布的版本，包含预发布版。发布时检查本次发布的标签。修改发布说明或替换附件后，可以在 `main` 分支点击 **Run workflow** 重新检查。

两份 README、中英文官网和新版本的发布说明都应包含完整的 13 段 GIF，每段在每页只出现一次。v0.5.0 发布说明仍可使用原有的 9 段，v0.3.0 和 v0.4.0 可保留完整的 6 段或 9 段。工作流会逐帧解码 GIF，并用 Chrome 打开官网两种语言共 26 个演示标签页。

发版时请同步更新这五个页面的 Windows x64 ZIP 和 SHA256 链接。工作流会下载两个文件、核对校验值并逐项读取压缩包，不会运行客户端。

使用 Python 3.12 在虚拟环境中安装检查依赖后，即可离线运行检查脚本的测试。

```sh
python -m pip install -r scripts/link_check/requirements.txt
python -m unittest discover -s scripts/link_check -v
```

客户端的验证命令如下。

```sh
npm test
npm run build
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
```

前端测试覆盖 Results 逐项切换、选中执行、补全和护栏二次确认。Windows 上可将 PostgreSQL 的 `initdb.exe` 和 `pg_ctl.exe` 加入 PATH，或用 `-PgBin` 指定所在目录，然后运行集成测试。

```powershell
.\scripts\test-postgres.ps1
```

脚本会在本机随机端口启动独立的临时集群，运行测试后清理。测试使用临时系统凭据和内存历史库，覆盖八条 SQL 全部成功、每个位置分别失败、保留已完成结果、逐条跳过、权限错误、Prod 写入授权、影响行数阈值、事务复核、Draft Diff 提交与回滚以及每批只新增一条历史。

若已有 127.0.0.1 上**独立且可以丢弃**的测试集群，使用 postgres 数据库和 postgres 用户，设置 `PG_GUARD_TEST_PORT` 及可选的 `PG_GUARD_TEST_PASSWORD` 后执行 `cargo test --workspace --locked -- --ignored`。可通过 `PG_GUARD_TEST_DATABASE` 单独指定桌面 IPC 测试所用的数据库。不要使用生产凭据或共享数据库。

### 目录职责

- `src-tauri/` 负责窗口启动、打开 SQLite、注册 IPC 和管理查询取消状态。
- `crates/pg-core/src/` 分为连接配置与历史（`storage`）、系统凭据（`vault`）、PostgreSQL 会话与系统目录（`postgres`）、语法树检查（`guard`）、确认策略（`policy`）、影响行数预估（`impact`）、行数阈值（`thresholds`）、事务复核（`transaction`）和表格编辑（`diff`）。
- `src/api/` 封装带类型的 IPC 调用，`src/features/` 按连接、对象树、工作台和虚拟网格拆分。后续可在会话创建处加入 SSH 隧道，在网格内接入 JSONB 树编辑器，通过独立系统目录查询扩展锁链监控。

采用 [MIT 许可证](LICENSE)。
