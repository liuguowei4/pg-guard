import { useLayoutEffect, useRef, useState } from "react";
import { ExternalLink, Github, Globe, Languages, Tag, X } from "lucide-react";
import { getVersion } from "@tauri-apps/api/app";
import { desktop } from "../../api/client";
import { version as buildVersion } from "../../../src-tauri/tauri.conf.json";
import mark from "../../../src-tauri/mark.svg";
import "./about.css";

const website = "https://liuguowei4.github.io/pg-guard/";
const repository = "https://github.com/liuguowei4/pg-guard";
const links = [
  { label: "Website (English)", href: website, icon: Globe },
  { label: "中文官网", href: website + "zh/", icon: Languages },
  { label: "GitHub repository", href: repository, icon: Github },
  { label: "Releases", href: repository + "/releases", icon: Tag },
];

export function AboutDialog({ onClose }: { onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [version, setVersion] = useState(buildVersion);

  useLayoutEffect(() => {
    const el = dialog.current!;
    el.showModal();
    if (desktop) getVersion().then(setVersion, () => setVersion(buildVersion));
    return () => el.close();
  }, []);

  return <dialog ref={dialog} className="about-dialog" aria-labelledby="about-title"
    aria-describedby="about-description" onCancel={onClose}>
    <header>
      <img src={mark} width="44" height="44" alt="" />
      <div>
        <h2 id="about-title">About PG Guard <span>v{version}</span></h2>
        <div>Local-first PostgreSQL desktop client</div>
      </div>
      <button aria-label="Close About" onClick={onClose}><X size={17}/></button>
    </header>
    <p id="about-description">SQL guard flags risky statements before you run them.
      Draft Diff shows the SQL for your grid edits before you commit.</p>
    <nav aria-label="Project links">
      {links.map(({ label, href, icon: Icon }) =>
        <a key={href} href={href} target="_blank" rel="noopener noreferrer">
          <Icon size={16}/>{label}<ExternalLink size={14}/>
        </a>)}
    </nav>
    <footer>
      <span>MIT license · No telemetry</span>
      <button className="primary" onClick={onClose}>Close</button>
    </footer>
  </dialog>;
}
