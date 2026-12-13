import { useEffect } from 'react';

/** Name the page in the tab, the history and a screen reader's page title. */
export function useDocumentTitle(title: string) {
    useEffect(() => {
        document.title = `${title} — offprint`;
    }, [title]);
}
