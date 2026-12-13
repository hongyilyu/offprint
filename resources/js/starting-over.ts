import { createContext, use, useEffect, useState } from 'react';

/** Start the page over, at an address or where it is. Every change of who is signed in does this: signing in,
 * signing out, a session that ended, and another account signing in from another tab. A page drawn for one
 * account shares nothing with the next, and an answer still on its way to the first must not land in the
 * second's page. A new page has none of the old one's requests. */
export type StartOver = (address?: string) => void;

type PageLocation = Pick<Location, 'reload' | 'replace'>;

/** The new page takes the old one's place in the browser's history, so Back can't bring the old one back
 * with what it held: an account's articles, or a typed password. */
export function pageLoader(location: PageLocation = window.location): StartOver {
    return (address) => (address === undefined ? location.reload() : location.replace(address));
}

/** A browser can still keep a page it left and show it again as it was. Such a page is loaded anew. */
export function reloadWhenRestored(location: PageLocation = window.location) {
    window.addEventListener('pageshow', (event) => {
        if (event.persisted) location.reload();
    });
}

export const StartingOver = createContext<StartOver>(pageLoader());

export function useStartOver(): StartOver {
    return use(StartingOver);
}

const KEY = 'offprint-started-over';

/** Leave word for the page that loads next that this one started over because another account signed in from
 * another tab. A browser that refuses storage goes without the word. */
export function noteStartingOver() {
    try {
        window.sessionStorage.setItem(KEY, '1');
    } catch {
        // The page still starts over.
    }
}

function forgetStartingOver() {
    try {
        window.sessionStorage.removeItem(KEY);
    } catch {
        // Nothing was read, so nothing is left to take away.
    }
}

/** Whether the page before this one left that word, until it is dismissed. The word is taken away once read,
 * so a later reload doesn't say it again. */
export function useStartedOver(): { startedOver: boolean; dismiss: () => void } {
    const [startedOver, setStartedOver] = useState(() => {
        try {
            return window.sessionStorage.getItem(KEY) !== null;
        } catch {
            return false;
        }
    });
    useEffect(forgetStartingOver, []);

    return { startedOver, dismiss: () => setStartedOver(false) };
}

/** The sign-in page takes the word away unsaid. By the time someone signs in from it, the word is about an
 * account that has since signed out. */
export function useStartingOverForgotten() {
    useEffect(forgetStartingOver, []);
}
