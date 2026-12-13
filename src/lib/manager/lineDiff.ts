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
