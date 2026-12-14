import type { Entry, EntryPage, StateChange } from './api';
import type { UnreadMove } from './library';

/** What an article's row and its feed's unread count show while changes to it cross reads of it.
 *
 * Three things are known about an article: what a page of a list said, with when that page was asked for;
 * what the server answered to a change made here, with when it answered; and the changes made here that it
 * hasn't answered yet. The first two are the server's word, and the later of them is the article as it stands,
 * "settled". The third is laid over it in the order the changes were made. Nothing here is undone: a change
 * the server refuses just stops being laid over.
 * `moments.ts` says what a moment is. */

/** A page of articles, with the moment it was asked for. */
export type AskedPage = EntryPage & { askedAt: number };

type EntryState = Pick<Entry, 'is_read' | 'is_starred'>;

/** The state the server last confirmed for each article changed here, with the moment it answered. */
export type ConfirmedEntries = Record<number, EntryState & { at: number }>;

/** A change the server has answered: its article, the list it was made from, and the moment of the answer. */
export type AnsweredChange = { entryId: number; from: string; at: number };

/** What the changes answered so far mean for a list asked for at `askedAt`, which may hold an article it
 * should no longer hold, or lack one it should.
 *
 * A list asked for after every answer is `fresh`. The list a change was made from keeps its rows while it
 * `holds` the article, so the clicked row stays under the pointer, and is `due` a re-read the next time it is
 * opened. Any other list has no clicked row to keep in place, so it is `read` again. So is the list a change
 * was made from once a read has taken the article out of it, because the change may have put the article
 * back. */
export function listAfterChanges(
    list: string,
    askedAt: number,
    answered: AnsweredChange[],
    holds: (entryId: number) => boolean,
): 'read' | 'due' | 'fresh' {
    const missed = answered.filter((change) => askedAt <= change.at);
    if (missed.some((change) => change.from !== list || !holds(change.entryId))) return 'read';

    return missed.length > 0 ? 'due' : 'fresh';
}

/** A change to an article. */
export type EntryChange = {
    /** The article as it stood settled in the row the change was made from, and the moment the server said
     * so. That is earlier than the click when the row had yet to be drawn again after an answer. */
    entry: Entry;
    entryAt: number;
    /** The list the change was made from, as `ShownEntry.list` names it. */
    from: string;
    change: StateChange;
};

export type ShownEntry = {
    /** The list the row is in, named by its query hash. */
    list: string;
    /** The article as the row shows it. */
    shown: Entry;
    /** The article as the server last said, and the moment it said so, for a change made from the row to
     * start from. */
    settled: Entry;
    settledAt: number;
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
            const answered = answer !== undefined && answer.at >= page.askedAt;
            const settled = answered ? withState(entry, answer) : entry;

            return {
                list,
                shown: applyChanges(
                    settled,
                    pending.filter((made) => made.entry.id === entry.id),
                ),
                settled,
                settledAt: answered ? answer.at : page.askedAt,
            };
        }),
    );
}

/** The article a change was made to, as it stands settled now: as it was then, or as an answer since. */
function settledNow(made: EntryChange, confirmed: ConfirmedEntries): Entry {
    const answer = confirmed[made.entry.id];

    return answer && answer.at > made.entryAt ? withState(made.entry, answer) : made.entry;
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
