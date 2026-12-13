import type { FeedStatus } from './api';
import { formatRelative } from './links';

/** A sentence saying where a feed's polling stands. Only a failed refresh reads as a problem. */
export function describeFeedStatus(status: FeedStatus, now = Date.now()): string {
    switch (status.state) {
        case 'waiting':
            return 'Waiting for the first fetch.';
        case 'refreshing':
            return 'Refreshing now, or the last refresh was interrupted.';
        case 'failing': {
            const retry = new Date(status.retry_at).getTime() > now ? formatRelative(status.retry_at, now) : 'soon';
            return `The last fetch failed: ${status.error}. Next try ${retry}.`;
        }
        case 'fetched':
            return `Fetched ${formatRelative(status.at, now)}.`;
    }
}
