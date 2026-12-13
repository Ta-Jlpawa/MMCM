import type { UiMessage } from "../generated/Commands";
import base from "./locales/zh-CN.json";
import { translate } from "./index";

// 只在旧版接口未附带消息键时使用原文模板。不要传入用户名称或配置内容。
const fixed = new Map<string, string>();
const templates: {key:string; parts:string[]; names:string[]}[] = [];
for (const module of ["errors", "progress", "backend", "native", "startup"] as const) {
  for (const [id, value] of Object.entries(base[module])) {
    const key = module+"."+id;
    const tokens = value.split(/\{(\w+)\}/);
    if (tokens.length === 1) fixed.set(value, key);
    else templates.push({key, parts:tokens.filter((_,i)=>!(i%2)), names:tokens.filter((_,i)=>!!(i%2))});
  }
}
templates.sort((a,b)=>b.parts.join("").length-a.parts.join("").length);

function legacy(raw:string): UiMessage | undefined {
  const key = fixed.get(raw);
  if (key) return {key, args:{}};
  if (!/\p{Script=Han}/u.test(raw)) return;
  outer: for (const {key,parts,names} of templates) {
    if (!raw.startsWith(parts[0]) || !raw.endsWith(parts[parts.length-1])) continue;
    const args: Record<string,string> = {};
    let pos = parts[0].length;
    for (let i=0;i<names.length;i++) {
      const end = i===names.length-1 ? raw.length-parts[i+1].length : raw.indexOf(parts[i+1], pos);
      if (end<=pos) continue outer;
      args[names[i]]=raw.slice(pos,end);
      pos=end+parts[i+1].length;
    }
    return {key,args};
  }
}

export function message(raw: string, ui?: UiMessage | null, depth = 0): string {
  if (!raw || depth>4) return raw;
  const mismatch = base.errors.sharedFileMismatch.split("{name}")[0];
  if (raw.startsWith(mismatch)) {
    const digestPrefix = base.errors.expectedActual.split("{algorithm}")[0] + "SHA-";
    const sizePrefix = base.errors.expectedBytes.split("{size}")[0];
    const extra = [raw.indexOf(sizePrefix), raw.indexOf(digestPrefix)].filter(i=>i>0);
    if (extra.length) {
      const start = Math.min(...extra);
      const parts = raw.slice(start).split(digestPrefix);
      return message(raw.slice(0,start), undefined, depth+1)
        + parts.map((v,i)=>message(i ? digestPrefix+v : v,undefined,depth+1)).join("");
    }
  }
  const data = ui ?? legacy(raw);
  if (data) {
    const args: Record<string, unknown> = {...data.args};
    for (const [name,value] of Object.entries(data.args)) {
      if (["error","reason","failure","official","mirror","details","detail","message","restore","cleanup"].includes(name))
        args[name] = message(value, undefined, depth+1);
      else if (name==="count" && /^\d+$/.test(value)) args[name] = Number(value);
    }
    const text = translate(data.key,args);
    return text===data.key ? raw : text;
  }
  if (raw.includes("；")) {
    const parts = raw.split("；").map(p=>message(p,undefined,depth+1));
    if (parts.join("；") !== raw) return parts.join(" · ");
  }
  if (raw.includes("\n")) return raw.split("\n").map(line=>message(line,undefined,depth+1)).join("\n");
  for (const sep of [" · ", "："]) {
    const at=raw.indexOf(sep);
    if(at<0) continue;
    const tail=raw.slice(at+sep.length);
    const translated=message(tail,undefined,depth+1);
    if(translated!==tail) return raw.slice(0,at)+ " · " + translated;
  }
  return raw;
}
