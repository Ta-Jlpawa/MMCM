import { invoke } from "@tauri-apps/api/core";
import type { ConfigFormat, ConfigValueKind } from "../generated/Config";
export type Candidate = {
    id: string;
    path: string;
    matched: boolean;
    linked: boolean;
};
export type Listing = {
    session: string;
    shared: boolean;
    files: Candidate[];
};
export type DocumentText = {
    text: string;
    stamp: string;
    format: ConfigFormat;
};
export type Atom = {
    start: number;
    end: number;
    kind: ConfigValueKind;
    value: string;
};
export type Field = {
    path: string[];
    scalar: Atom;
    editable: boolean;
    comment: string;
    items: Atom[] | null;
};
export type Form = {
    fields: Field[];
    sections: {
        path: string[];
        comment: string;
    }[];
    error: string | null;
};
export type ListItem = {
    original: number | null;
    value: string;
    kind: ConfigValueKind;
};
export const editorCommand = <T>(kind: string, args: Record<string, unknown>) => invoke<T>("config_editor", { request: { kind, ...args } });
export function literal(kind: ConfigValueKind, value: string, format: ConfigFormat) {
    if (kind === "string") {
        const quoted = JSON.stringify(value);
        return format === "toml" ? quoted.replace(/\x7f/g, "\\u007F") : quoted;
    }
    if (kind === "boolean")
        return value === "true" ? "true" : "false";
    // 数字由 Rust 解析器校验，禁止把表单输入拼接为其他键、注释或结构。
    if (!value || !/^[+\-0-9a-fA-Fxob_.eE]+$/.test(value) || !/[0-9]/.test(value))
        throw new Error("请输入完整的数字");
    if (kind === "integer" && !/^[+-]?(?:[0-9][0-9_]*|0[xX][0-9a-fA-F_]+|0o[0-7_]+|0b[01_]+)$/.test(value))
        throw new Error("此配置项需要整数");
    if (kind === "float") {
        if (!/^[+-]?[0-9][0-9_]*(?:\.[0-9][0-9_]*)?(?:[eE][+-]?[0-9][0-9_]*)?$/.test(value))
            throw new Error("此配置项需要数字，可使用小数或科学计数法");
        if (!/[.eE]/.test(value))
            return value + ".0";
    }
    return value;
}
type Patch = {
    start: number;
    end: number;
    text: string;
};
export function replaceSpans(source: string, patches: Patch[]) {
    let pos = 0;
    const chunks: string[] = [];
    for (const p of patches.sort((a, b) => a.start - b.start || a.end - b.end)) {
        if (p.start < pos)
            throw new Error("编辑区间已变化，请切换文本模式检查");
        chunks.push(source.slice(pos, p.start), p.text);
        pos = p.end;
    }
    chunks.push(source.slice(pos));
    return chunks.join("");
}
// 只改元素和其分隔逗号，保留未编辑元素的字面量、空白和注释。
export function renderList(source: string, field: Field, rows: ListItem[], format: ConfigFormat) {
    const { start, end } = field.scalar, raw = source.slice(start, end), old = field.items ?? [];
    const edits: Patch[] = [];
    const kept = new Map(rows.filter(r => r.original !== null).map(r => [r.original, r]));
    const additions = rows.filter(r => r.original === null).map(r => literal(r.kind, r.value, format));
    const lastOld = rows.filter(r => r.original !== null).at(-1)?.original;
    const commas = old.map((a, i) => {
        const from = a.end - start, gap = raw.slice(from, (old[i + 1]?.start ?? end - 1) - start);
        const match = /#[^\r\n]*|,/g;
        for (const m of gap.matchAll(match))
            if (m[0] === ",")
                return from + m.index!;
        return -1;
    });
    const trailing = commas.length > 0 && commas[commas.length - 1] >= 0;
    old.forEach((a, i) => {
        const row = kept.get(i);
        if (!row || row.value !== a.value)
            edits.push({ start: a.start - start, end: a.end - start, text: row ? literal(row.kind, row.value, format) : "" });
        if (commas[i] >= 0 && (!row || (i === lastOld && !additions.length && !trailing)))
            edits.push({ start: commas[i], end: commas[i] + 1, text: "" });
    });
    if (additions.length) {
        if (lastOld != null && commas[lastOld] < 0)
            edits.push({ start: old[lastOld].end - start, end: old[lastOld].end - start, text: "," });
        const multiline = raw.includes("\n"), newline = raw.includes("\r\n") ? "\r\n" : "\n";
        let insert = end - start - 1;
        let text: string;
        if (multiline) {
            const closeIndent = raw.slice(raw.lastIndexOf("\n") + 1, -1);
            const ownLine = /^[ \t]*$/.test(closeIndent);
            if (ownLine)
                insert -= closeIndent.length;
            let indent = (ownLine ? closeIndent : "") + "  ";
            for (let i = old.length - 1; i >= 0; i--) {
                const prefix = source.slice(source.lastIndexOf("\n", old[i].start - 1) + 1, old[i].start);
                if (/^[ \t]*$/.test(prefix)) {
                    indent = prefix;
                    break;
                }
            }
            text = (ownLine ? "" : newline) + additions.map(v => indent + v).join("," + newline) + (trailing ? "," : "") + newline;
        }
        else {
            text = (lastOld != null ? " " : "") + additions.join(", ") + (trailing ? "," : "");
        }
        edits.push({ start: insert, end: insert, text });
    }
    return replaceSpans(raw, edits);
}
export function indentation(value: string, start: number, end: number, outdent: boolean) {
    if (start === end && !outdent) {
        return { from: start, to: end, text: "\t", start: start + 1, end: end + 1 };
    }
    const from = start === 0 ? 0 : value.lastIndexOf("\n", start - 1) + 1;
    // 选择终点恰好落在下一行行首时，该行不参与缩进。
    const last = end > start && value[end - 1] === "\n" ? end - 1 : end;
    const newline = value.indexOf("\n", last);
    const to = newline === -1 ? value.length : newline;
    const block = value.slice(from, to);
    const firstRemoved = outdent ? block.match(/^(?:\t| {1,4})/)?.[0].length ?? 0 : 0;
    const text = outdent ? block.replace(/^(?:\t| {1,4})/gm, "") : block.replace(/^/gm, "\t");
    const newStart = outdent ? Math.max(from, start - firstRemoved) : start + 1;
    // 反缩进可能删掉选区末端所在的空白，终点最多退到该行行首。
    const lastLine = from + text.lastIndexOf("\n") + 1;
    const newEnd = Math.max(newStart, lastLine, end + text.length - block.length);
    return { from, to, text, start: newStart, end: newEnd };
}

export function indentText(event: KeyboardEvent & { currentTarget: HTMLTextAreaElement }) {
    if (event.key !== "Tab" || event.ctrlKey || event.altKey || event.metaKey || event.isComposing) return;
    event.preventDefault();
    const input = event.currentTarget;
    const { selectionStart, selectionEnd, selectionDirection, scrollTop, scrollLeft } = input;
    const edit = indentation(input.value, selectionStart, selectionEnd, event.shiftKey);
    if (edit.text === input.value.slice(edit.from, edit.to)) return;
    input.setSelectionRange(edit.from, edit.to);
    // WebView2 的原生插入命令保留撤销记录，并触发与键入相同的 input 事件。
    if (!document.execCommand(edit.text ? "insertText" : "delete", false, edit.text)) {
        input.setRangeText(edit.text, edit.from, edit.to);
        input.dispatchEvent(new Event("input", { bubbles: true }));
    }
    input.setSelectionRange(edit.start, edit.end, selectionDirection);
    input.scrollTop = scrollTop;
    input.scrollLeft = scrollLeft;
}

// textarea 使用 LF；将未改动的两端映射回磁盘原文，新增行沿用文档换行。
export function textareaEdit(old: string, next: string) {
    if (!old.includes("\r"))
        return next;
    const normalized = old.replace(/\r\n?/g, "\n");
    let a = 0, b = 0;
    while (a < next.length && a < normalized.length && next[a] === normalized[a])
        a++;
    while (b < next.length - a && b < normalized.length - a && next[next.length - 1 - b] === normalized[normalized.length - 1 - b])
        b++;
    let i = 0, j = 0;
    const position = (n: number) => { while (j < n) {
        i += old[i] === "\r" && old[i + 1] === "\n" ? 2 : 1;
        j++;
    } return i; };
    const head = position(a), tail = position(normalized.length - b);
    const newline = old.match(/\r\n|\r|\n/)![0];
    const changed = next.slice(a, next.length - b);
    const endings = old.slice(head, tail).match(/\r\n?|\n/g) ?? [];
    let index = 0;
    return old.slice(0, head) + changed.replace(/\n/g, () => endings[index++] ?? newline) + old.slice(tail);
}
export type DiffLine = {
    op: string;
    line: number;
    text: string;
};
export function lineDiff(before: string, after: string, limit: number) {
    if (before === after)
        return { count: 0, lines: [] };
    const lines = (s: string) => s.match(/[^\r\n]*(?:\r\n|\n|\r)|[^\r\n]+$/g) ?? [];
    const a = lines(before), b = lines(after), out: DiffLine[] = [];
    let count = 0;
    function emit(op: string, line: number, text: string) {
        if (count < limit)
            out.push({ op, line, text });
        count++;
    }
    let start = 0, ae = a.length, be = b.length;
    while (start < ae && start < be && a[start] === b[start])
        start++;
    while (ae > start && be > start && a[ae - 1] === b[be - 1]) {
        ae--;
        be--;
    }
    // 以两侧唯一的相同行构造有序锚点，避免大文件逐行比较产生平方级开销。
    const unique = (v: string[], end: number) => {
        const m = new Map<string, number>();
        for (let i = start; i < end; i++)
            m.set(v[i], m.has(v[i]) ? -1 : i);
        return m;
    };
    const left = unique(a, ae), right = unique(b, be);
    const anchors: {
        i: number;
        j: number;
        prev: number;
    }[] = [], tails: number[] = [];
    for (let i = start; i < ae; i++) {
        const j = right.get(a[i]);
        if (left.get(a[i]) !== i || j === undefined || j < 0)
            continue;
        let lo = 0, hi = tails.length;
        while (lo < hi) {
            const mid = (lo + hi) >>> 1;
            if (anchors[tails[mid]].j < j)
                lo = mid + 1;
            else
                hi = mid;
        }
        anchors.push({ i, j, prev: lo ? tails[lo - 1] : -1 });
        tails[lo] = anchors.length - 1;
    }
    const chain: {
        i: number;
        j: number;
    }[] = [];
    for (let k = tails.at(-1) ?? -1; k >= 0; k = anchors[k].prev)
        chain.push(anchors[k]);
    chain.reverse().push({ i: ae, j: be });
    let i = start, j = start;
    for (const anchor of chain) {
        while (i < anchor.i && j < anchor.j && a[i] === b[j]) {
            i++;
            j++;
        }
        let endA = anchor.i, endB = anchor.j;
        while (endA > i && endB > j && a[endA - 1] === b[endB - 1]) {
            endA--;
            endB--;
        }
        while (i < endA) {
            emit("−", i + 1, a[i]);
            i++;
        }
        while (j < endB) {
            emit("+", j + 1, b[j]);
            j++;
        }
        i = anchor.i + 1;
        j = anchor.j + 1;
    }
    return { count, lines: out };
}
