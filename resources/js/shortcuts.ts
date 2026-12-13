import { useEffect, useRef } from 'react';

/** Run single-key shortcuts such as `j` and `k`, except while the reader types in a field or holds a
 * modifier, so a browser or screen reader shortcut still works. */
export function useShortcuts(handlers: Record<string, () => void>) {
    const current = useRef(handlers);
    useEffect(() => {
        current.current = handlers;
    });

    useEffect(() => {
        function onKeyDown(event: KeyboardEvent) {
            if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
            if (isEditable(event.target)) return;

            const handler = current.current[event.key];
            if (!handler) return;
            event.preventDefault();
            handler();
        }

        window.addEventListener('keydown', onKeyDown);
        return () => window.removeEventListener('keydown', onKeyDown);
    }, []);
}

function isEditable(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;

    return target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName);
}
