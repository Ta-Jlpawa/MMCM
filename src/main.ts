import { mount } from "svelte";
import App from "./lib/manager/Manager.svelte";
import "./lib/manager/manager.css";
import "./lib/components/motion.css";

const target = document.getElementById("app");
if (!target) throw new Error("APP_ROOT_MISSING");

// 桌面界面禁用网页菜单及刷新、打印、另存为快捷键，保留常用编辑快捷键。
document.addEventListener("contextmenu", (event) => event.preventDefault());
document.addEventListener(
  "keydown",
  (event) => {
    if (
      event.key === "F5" ||
      event.key === "F12" ||
      ((event.ctrlKey || event.metaKey) &&
        ["r", "p", "s"].includes(event.key.toLowerCase()))
    ) {
      event.preventDefault();
    }
  },
  { capture: true },
);

import { initializeLanguage, tr } from "./lib/i18n";
import { notify } from "./lib/components/toasts";

void initializeLanguage().catch(() => ["language.json"]).then(warnings => {
  mount(App, { target });
  if (warnings.length) notify(() => tr("settings.invalidPacks", { files: warnings.join(", ") }), "warning");
});
