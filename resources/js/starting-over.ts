import { createContext, use, useEffect, useState } from 'react';

/** Start the page over, at an address or where it is. Every change of who is signed in does this: signing in,
 * signing out, a session that ended, and another account signing in from another tab. A page drawn for one
 * account shares nothing with the next, and an answer still on its way to the first must not land in the
 * second's page. A new page has none of the old one's requests. */
export type StartOver = (address?: string) => void;

type PageLocation = Pick<Location, 'reload' | 'replace'>;

/** The new page takes the old one's place in the browser's history, so Back doesn't land on the old one's
 * entry with what it held: an account's articles, or a typed password. */
export function pageLoader(location: PageLocation = window.location): StartOver {
    const reload = () => location.reload();

    return (address) => {
        // Back pressed before the new page arrives calls the load off, and would strand a page that has
        // already left and won't start over again. It is loaded again where Back took it, each time Back is
        // pressed.
        window.addEventListener('popstate', reload);
        if (address === undefined) location.reload();
        else location.replace(address);
    };
}

/** A browser can keep a page it left and show it again as it was, even after the account signed out or
 * another signed in from another tab. So a page is emptied, with `empty`, as it is put away, and one that is
 * shown again is loaded anew. Emptied on the way out, it has nothing to show while that load is on its way. */
export function leaveNothingBehind(empty: () => void, location: PageLocation = window.location) {
    const loadAnew = pageLoader(location);
    window.addEventListener('pagehide', empty);
    window.addEventListener('pageshow', (event) => {
        if (!event.persisted) return;
        empty();
        loadAnew();
    });
}

export const StartingOver = createContext<StartOver>(pageLoader());

export function useStartOver(): StartOver {
    return use(StartingOver);
}

const KEY = 'offprint-started-over';

/** Leave word for the page that loads next that this one started over because another account signed in from
 * another tab. A browser that refuses storage goes without the word. */
export function noteOtherAccount() {
    try {
        window.sessionStorage.setItem(KEY, '1');
    } catch {
        // The page still starts over.
    }
}

function forgetOtherAccount() {
    try {
        window.sessionStorage.removeItem(KEY);
    } catch {
        // Nothing was read, so nothing is left to take away.
    }
}

/** Whether the page before this one left that word, until it is dismissed. The word is taken away once read,
 * so a later reload doesn't say it again. */
export function useOtherAccountNote(): { startedOver: boolean; dismiss: () => void } {
    const [startedOver, setStartedOver] = useState(() => {
        try {
            return window.sessionStorage.getItem(KEY) !== null;
        } catch {
            return false;
        }
    });
    useEffect(forgetOtherAccount, []);

    return { startedOver, dismiss: () => setStartedOver(false) };
}

/** The sign-in page takes the word away unsaid. By the time someone signs in from it, the word is about an
 * account that has since signed out. */
export function useOtherAccountForgotten() {
    useEffect(forgetOtherAccount, []);
}
