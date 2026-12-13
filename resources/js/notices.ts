/** One sentence at a time about a change that failed and has no form to say so in. The page shows it until
 * the next one arrives or it is dismissed. */

let current: string | null = null;
const listeners = new Set<() => void>();

export function showNotice(message: string | null) {
    current = message;
    for (const listener of listeners) listener();
}

export function currentNotice(): string | null {
    return current;
}

export function onNoticeChange(listener: () => void): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
}
