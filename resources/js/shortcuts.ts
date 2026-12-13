import { useEffect, useRef } from 'react';

type Handlers = Record<string, () => void>;

/** Run single-key shortcuts such as `j` and `k`, also with Caps Lock on, except while the reader types in a
 * field or holds a modifier, so a browser or screen reader shortcut still works. With `repeat: false`, holding
 * the key down runs it once. */
export function useShortcuts(handlers: Handlers, { repeat = true }: { repeat?: boolean } = {}) {
    const current = useRef(handlers);
    useEffect(() => {
        current.current = handlers;
    });

    useEffect(() => {
        function onKeyDown(event: KeyboardEvent) {
            const handler = shortcutFor(event, current.current, { repeat });
            if (!handler) return;
            event.preventDefault();
            handler();
        }

        window.addEventListener('keydown', onKeyDown);
        return () => window.removeEventListener('keydown', onKeyDown);
    }, [repeat]);
}

export function shortcutFor(
    event: KeyboardEvent,
    handlers: Handlers,
    { repeat }: { repeat: boolean },
): (() => void) | undefined {
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if ((event.repeat && !repeat) || isEditable(event.target)) return;

    return handlers[event.key.toLowerCase()];
}

function isEditable(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;

    return target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName);
}
