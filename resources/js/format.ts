import type { Entry, FeedStatus } from './types';

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

function span(milliseconds: number): string {
    if (milliseconds < HOUR) return `${Math.max(1, Math.round(milliseconds / MINUTE))} min`;
    if (milliseconds < 2 * DAY) return plural(Math.round(milliseconds / HOUR), 'hour');
    if (milliseconds < 60 * DAY) return plural(Math.round(milliseconds / DAY), 'day');
    if (milliseconds < 730 * DAY) return plural(Math.round(milliseconds / (30 * DAY)), 'month');

    return plural(Math.round(milliseconds / (365 * DAY)), 'year');
}

/** "just now", "12 min ago", "3 hours ago", "5 months ago". */
export function ago(iso: string, now = Date.now()): string {
    const elapsed = Math.max(0, now - new Date(iso).getTime());

    return elapsed < MINUTE ? 'just now' : `${span(elapsed)} ago`;
}

/** "in 20 min", or "soon" once the time has passed. */
export function until(iso: string, now = Date.now()): string {
    const remaining = new Date(iso).getTime() - now;

    return remaining > 0 ? `in ${span(remaining)}` : 'soon';
}

const weekday = new Intl.DateTimeFormat('en-GB', { weekday: 'long', day: 'numeric', month: 'long' });
const dated = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'long', year: 'numeric' });

/** "Today", "Yesterday", "Monday 9 December", and the full date once it is most of a year back. */
function dayLabel(iso: string): string {
    const date = new Date(iso);
    const daysBack = Math.round((startOfDay(Date.now()) - startOfDay(date.getTime())) / DAY);
    if (daysBack === 0) return 'Today';
    if (daysBack === 1) return 'Yesterday';

    return daysBack < 300 ? weekday.format(date) : dated.format(date);
}

/** Items in runs that share a local day, in the order given. `at` reads an item's moment. */
export function byDay<Item>(items: Item[], at: (item: Item) => string): { day: string; items: Item[] }[] {
    const days: { key: number; day: string; items: Item[] }[] = [];
    for (const item of items) {
        const key = startOfDay(new Date(at(item)).getTime());
        const last = days.at(-1);
        if (last?.key === key) last.items.push(item);
        else days.push({ key, day: dayLabel(at(item)), items: [item] });
    }

    return days;
}

function startOfDay(time: number): number {
    return new Date(time).setHours(0, 0, 0, 0);
}

export const FETCHING = 'Fetching now.';

export function describeStatus(status: FeedStatus, now = Date.now()): string {
    switch (status.state) {
        case 'waiting':
            return 'Waiting for the first fetch.';
        case 'failing': {
            const next = status.failures > 1 ? `Failed ${status.failures} times; next try` : 'Next try';

            return `${sentence(status.error)} ${next} ${until(status.retry_at, now)}.`;
        }
        case 'fetched':
            return `Fetched ${ago(status.at, now)}.`;
    }
}

/** The server's reason, a lowercase clause, as a sentence of its own. */
function sentence(text: string): string {
    return `${text.charAt(0).toUpperCase()}${text.slice(1)}.`;
}

export function plural(count: number, noun: string): string {
    return `${count} ${noun}${count === 1 ? '' : 's'}`;
}

/** The article's address when it is a web page. A feed can carry any scheme, and only these are safe to
 * offer as a link. */
export function entryLink(entry: Entry): string | null {
    return entry.url && /^https?:\/\//i.test(entry.url) ? entry.url : null;
}
