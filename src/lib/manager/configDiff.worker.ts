import { lineDiff } from "./configEditing";
self.onmessage = (event: MessageEvent<{
    before: string;
    after: string;
    limit: number;
}>) => {
    self.postMessage(lineDiff(event.data.before, event.data.after, event.data.limit));
};
