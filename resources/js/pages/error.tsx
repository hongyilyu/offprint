import { Link } from '@inertiajs/react';

import { ReaderLayout } from '../reader-layout';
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

// A signed-in account keeps its sidebar around the error. A guest, or a failure that took the library with it,
// gets the page alone.
Error.layout = (props: { library?: unknown }) => (props.library ? ReaderLayout : null);
