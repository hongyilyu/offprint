import type { PendingVisit } from '@inertiajs/core';
import { router, useHttp, usePage } from '@inertiajs/react';
import { createContext, type ReactNode, useContext, useEffect, useState } from 'react';

import { leavesPage } from './http';
import { feedsOf, type Library, type Refresh, refreshes, refreshingAnnouncement, reloadAfter } from './library';
import { RefreshGlyph } from './marks';
import { type Refreshable, type Stream, streamBody } from './stream';
import { Button, BUTTON, ICON } from './ui';

/** The one refresh a reader can have under way, the library it reads feeds from, and how to start it. */
type Slot = { running: Refresh | null; library: Library; start: (target: Refreshable) => void };

/** Where the refresh under way stands: asked for, answered and waiting for the page it ends on to settle, or
 * reloading that page. */
type Phase = 'fetching' | 'answered' | 'reloading';

const SlotContext = createContext<Slot | null>(null);

/** The frame renders it, so the refresh outlives visits between reader pages. The request isn't a visit, so a visit
 * can't cancel it, and the page reloaded when it ends is the one shown then. */
export function RefreshProvider({
    library,
    stream,
    children,
}: {
    library: Library;
    stream?: Stream;
    children: ReactNode;
}) {
    const [underWay, setUnderWay] = useState<{ running: Refresh; phase: Phase } | null>(null);
    const [announcement, setAnnouncement] = useState('');
    const visiting = useVisitUnderWay();
    const { url } = usePage();
    const http = useHttp({});

    // A visit under way may have read the feeds before the refresh stored them, so the reload waits for its page.
    // Back and Forward aren't visits: they change the address first and put their page back later, so it also waits
    // for that page...
    useEffect(() => {
        if (underWay?.phase !== 'answered' || visiting || !addressShown(url)) return;
        setUnderWay({ ...underWay, phase: 'reloading' });
        router.reload({
            ...reloadAfter(library, underWay.running, stream),
            onFinish: (visit) => {
                // A visit that lands another page, Back and the All/Unread control cancel it, and the page shown then
                // needs the reload instead...
                if (visit.cancelled) {
                    setUnderWay({ ...underWay, phase: 'answered' });
                } else {
                    setUnderWay(null);
                    setAnnouncement('Refresh finished.');
                }
            },
        });
    }, [underWay, visiting, url, library, stream]);

    function start(target: Refreshable) {
        if (underWay) return;
        const running = { target, feedIds: feedsOf(library, target) };
        setUnderWay({ running, phase: 'fetching' });
        setAnnouncement(refreshingAnnouncement(library, target));
        http.transform(() => streamBody(target));
        void http
            .post('/app/feed-refreshes', {
                onHttpException: leavesPage,
                onFinish: () => setUnderWay({ running, phase: 'answered' }),
            })
            .catch(() => {});
    }

    return (
        <SlotContext value={{ running: underWay?.running ?? null, library, start }}>
            {children}
            <p role="status" className="sr-only">
                {announcement}
            </p>
        </SlotContext>
    );
}

export function useRefresh(): Slot {
    const slot = useContext(SlotContext);
    if (!slot) throw new Error('useRefresh needs a RefreshProvider around it.');

    return slot;
}

export function RefreshButton({ target }: { target: Refreshable }) {
    const { running, library, start } = useRefresh();
    const spinning = refreshes(library, running, target);
    const unavailable = running !== null || feedsOf(library, target).length === 0;

    // Without motion a spinning glyph stands still, so a running button also stays undimmed on the selected shade,
    // which differs from the surface in every accent. Only the glyph takes the accent, since accent text on that shade
    // reads under 4.5:1 in the light blue and orange accents...
    const runningStyle = spinning ? 'bg-selected! aria-disabled:opacity-100!' : '';
    const glyphColour = spinning ? 'text-accent' : '';

    if (target.kind === 'all') {
        const name = spinning ? 'Refreshing all feeds' : 'Refresh all feeds';
        return (
            <Button
                className={`${ICON} ${runningStyle}`}
                aria-label={name}
                title={name}
                unavailable={unavailable}
                onClick={() => start(target)}
            >
                <RefreshGlyph spinning={spinning} className={`size-4 ${glyphColour}`} />
            </Button>
        );
    }

    return (
        <Button className={`${BUTTON} gap-1.5 ${runningStyle}`} unavailable={unavailable} onClick={() => start(target)}>
            <RefreshGlyph spinning={spinning} className={`size-3.5 ${glyphColour}`} />
            {spinning ? 'Refreshing' : 'Refresh'}
        </Button>
    );
}

/** Whether the page on screen is the one the address names. Inertia writes each page's url to the address before it
 * shows that page, so with no visit under way the two differ only while Back or Forward puts its page back. */
function addressShown(url: string): boolean {
    const shown = new URL(url, window.location.href);

    return shown.pathname === window.location.pathname && shown.search === window.location.search;
}

/** Whether a visit that puts a page on screen is under way, unlike a reload in the background or a prefetch. */
function useVisitUnderWay(): boolean {
    const [visit, setVisit] = useState<PendingVisit | null>(null);
    useEffect(() => {
        const stopStarts = router.on('start', ({ detail }) => {
            if (!detail.visit.async && !detail.visit.prefetch) setVisit(detail.visit);
        });
        const stopFinishes = router.on('finish', ({ detail }) =>
            setVisit((current) => (current === detail.visit ? null : current)),
        );

        return () => {
            stopStarts();
            stopFinishes();
        };
    }, []);

    return visit !== null;
}
