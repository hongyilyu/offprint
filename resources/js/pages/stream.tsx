import { Head, Link, usePage } from '@inertiajs/react';

import { Wordmark } from '../marks';
import { BUTTON } from '../ui';

export default function Stream() {
    const { user } = usePage().props;

    return (
        <main className="flex min-h-screen items-start justify-between gap-4 bg-bg p-5 font-ui text-[14px] text-ink">
            <Head title="All articles" />
            <Wordmark className="text-[1.6rem]" />
            <div className="flex items-center gap-3">
                <span className="text-muted">{user?.email}</span>
                <Link href="/app/session" method="delete" as="button" className={BUTTON}>
                    Sign out
                </Link>
            </div>
        </main>
    );
}
