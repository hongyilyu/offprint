import { Link } from '@inertiajs/react';

import { BUTTON, NotFound, PageMessage } from '../ui';

export default function Error({ error }: { error: { status: number; message: string } }) {
    if (error.status === 404) {
        return <NotFound />;
    }

    return (
        <PageMessage
            title={error.message}
            action={
                <Link href="/app" className={BUTTON}>
                    Go to all articles
                </Link>
            }
        >
            The server answered {error.status}.
        </PageMessage>
    );
}
