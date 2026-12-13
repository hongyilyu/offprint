import { Link, useNavigate } from '@tanstack/react-router';
import type { ReactNode } from 'react';

import type { Stream } from './stream';

/** A link to a stream's page that keeps the "unread only" choice. It marks itself while its page is open. */
export function StreamLink({
    stream,
    className,
    onClick,
    label,
    children,
}: {
    stream: Stream;
    className?: string;
    onClick?: () => void;
    /** What the link is called when its content alone doesn't say, as a count beside a name doesn't. */
    label?: string;
    children: ReactNode;
}) {
    const shared = {
        className,
        onClick,
        'aria-label': label,
        search: true,
        activeOptions: { exact: true, includeSearch: false },
    } as const;

    switch (stream.kind) {
        case 'all':
            return (
                <Link to="/" {...shared}>
                    {children}
                </Link>
            );
        case 'starred':
            return (
                <Link to="/starred" {...shared}>
                    {children}
                </Link>
            );
        case 'feed':
            return (
                <Link to="/feeds/$feedId" params={{ feedId: String(stream.feedId) }} {...shared}>
                    {children}
                </Link>
            );
        case 'folder':
            return (
                <Link to="/folders/$name" params={{ name: stream.name }} {...shared}>
                    {children}
                </Link>
            );
    }
}

/** Go to a stream's page. `replace` swaps the current history entry, for a page whose address just changed. */
export function useOpenStream(): (stream: Stream, options?: { replace?: boolean }) => void {
    const navigate = useNavigate();

    return (stream, options) => {
        const shared = { search: true, replace: options?.replace } as const;
        switch (stream.kind) {
            case 'all':
                return void navigate({ to: '/', ...shared });
            case 'starred':
                return void navigate({ to: '/starred', ...shared });
            case 'feed':
                return void navigate({ to: '/feeds/$feedId', params: { feedId: String(stream.feedId) }, ...shared });
            case 'folder':
                return void navigate({ to: '/folders/$name', params: { name: stream.name }, ...shared });
        }
    };
}
