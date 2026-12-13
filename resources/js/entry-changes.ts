import type { Entry, EntryPage, StateChange } from './api';
import type { UnreadMove } from './library';

/** What an article's row and its feed's unread count show while changes to it cross reads of it.
 *
 * Three things are known about an article: what a page of a list said, with when that page was asked for;
 * what the server answered to a change made here, with when it answered; and the changes made here that it
 * hasn't answered yet. The first two are the server's word, and the later of them is the article as it stands,
 * "settled". The third is laid over it in the order the changes were made. Nothing here is undone: a change
 * the server refuses just stops being laid over. */

/** A page of articles, with when it was asked for on this page's clock. */
export type AskedPage = EntryPage & { askedAt: number };

type EntryState = Pick<Entry, 'is_read' | 'is_starred'>;

/** The state the server last confirmed for each article changed here, with when it answered. */
export type ConfirmedEntries = Record<number, EntryState & { at: number }>;

/** A change to an article: the article as it stood settled when the change was made, when that was, and what
 * to change. */
export type EntryChange = { entry: Entry; at: number; change: StateChange };

export type ShownEntry = {
    /** The article as the row shows it. */
    entry: Entry;
    /** The article as the server last said, for a change made from the row to start from. */
    settled: Entry;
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

/** A stream's loaded articles as the page shows them. */
export function shownEntries(pages: AskedPage[], confirmed: ConfirmedEntries, pending: EntryChange[]): ShownEntry[] {
    return pages.flatMap((page) =>
        page.entries.map((entry) => {
            const answer = confirmed[entry.id];
            const settled = answer && answer.at >= page.askedAt ? withState(entry, answer) : entry;

            return {
                entry: applyChanges(
                    settled,
                    pending.filter((made) => made.entry.id === entry.id),
                ),
                settled,
            };
        }),
    );
}

/** The article a change was made to, as it stands settled now: as it was then, or as an answer since. */
function settledNow(made: EntryChange, confirmed: ConfirmedEntries): Entry {
    const answer = confirmed[made.entry.id];

    return answer && answer.at > made.at ? withState(made.entry, answer) : made.entry;
}

function unreadMove(from: Entry, to: EntryState): UnreadMove {
    return { feedId: from.feed_id, by: Number(!to.is_read) - Number(!from.is_read) };
}

/** How far the changes still on their way move their feeds' unread counts: for each article, from how it
 * stands settled to how its row shows it. */
export function pendingMoves(pending: EntryChange[], confirmed: ConfirmedEntries): UnreadMove[] {
    const byEntry = new Map<number, EntryChange[]>();
    for (const made of pending) byEntry.set(made.entry.id, [...(byEntry.get(made.entry.id) ?? []), made]);

    return [...byEntry.values()].map((changes) => {
        const settled = settledNow(changes[0], confirmed);

        return unreadMove(settled, applyChanges(settled, changes));
    });
}

/** How far the server's answer to a change moved its feed's unread count. An answer that left the article as
 * it stood, as after an earlier change to it was refused, moves nothing. */
export function answeredMove(made: EntryChange, confirmed: ConfirmedEntries, saved: Entry): UnreadMove {
    return unreadMove(settledNow(made, confirmed), saved);
}
