import { createContext, use, useEffect, useState } from 'react';

/** Start the page over, at an address or where it is. Every change of who is signed in does this: signing in,
 * signing out, a session that ended, and another account signing in from another tab. A page drawn for one
 * account shares nothing with the next, and an answer still on its way to the first must not land in the
 * second's page. A new page has none of the old one's requests. */
export type StartOver = (address?: string) => void;

export const loadPage: StartOver = (address) =>
    address === undefined ? window.location.reload() : window.location.assign(address);

export const StartingOver = createContext<StartOver>(loadPage);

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

    useEffect(() => {
        try {
            window.sessionStorage.removeItem(KEY);
        } catch {
            // Nothing was read, so nothing is left to take away.
        }
    }, []);

    return { startedOver, dismiss: () => setStartedOver(false) };
}
