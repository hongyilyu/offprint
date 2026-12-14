import type { Entry, EntryPage, StateChange } from './api';

/** What an article's row shows while changes to it cross reads of it.
 *
 * Three things are known about an article: what a page of a list said, with when that page was asked for;
 * what the server answered to a change made here, with when it answered; and the changes made here that it
 * hasn't answered yet. The first two are the server's word, and the later of them is the article as it stands,
 * "settled". The third is laid over it in the order the changes were made. Nothing here is undone: a change
 * the server refuses just stops being laid over. */

let moments = 0;

/** The order things happened in on this page: a list asked for, an answer received. A moment is a count, not a
 * clock reading. A browser may round its clock until two moments read the same, and only their order is ever
 * compared. */
export function nextMoment(): number {
    moments += 1;

    return moments;
}

/** A page of articles, with the moment it was asked for. */
export type AskedPage = EntryPage & { askedAt: number };

type EntryState = Pick<Entry, 'is_read' | 'is_starred'>;

/** The state the server last confirmed for each article changed here, with the moment it answered. */
export type ConfirmedEntries = Record<number, EntryState & { at: number }>;

/** A change to an article, and the list it was made from, as `ShownEntry.list` names it. */
export type EntryChange = { entryId: number; from: string; change: StateChange };

export type ShownEntry = {
    /** The list the row is in, named by its query hash. */
    list: string;
    /** The article as the row shows it. */
    shown: Entry;
};

function withState(entry: Entry, { is_read, is_starred }: EntryState): Entry {
    return { ...entry, is_read, is_starred };
}

function applyChanges(settled: Entry, changes: EntryChange[]): Entry {
    return changes.reduce(
        (entry, { change }) =>
            withState(entry, {
                is_read: change.read ?? entry.is_read,
                is_starred: change.starred ?? entry.is_starred,
            }),
        settled,
    );
}

/** The loaded articles of the list named `list`, as the page shows them. */
export function shownEntries(
    list: string,
    pages: AskedPage[],
    confirmed: ConfirmedEntries,
    pending: EntryChange[],
): ShownEntry[] {
    return pages.flatMap((page) =>
        page.entries.map((entry) => {
            const answer = confirmed[entry.id];
            const settled = answer !== undefined && answer.at >= page.askedAt ? withState(entry, answer) : entry;

            return {
                list,
                shown: applyChanges(
                    settled,
                    pending.filter((made) => made.entryId === entry.id),
                ),
            };
        }),
    );
}
