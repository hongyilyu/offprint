import { Link } from '@inertiajs/react';

import { Wordmark } from '../marks';

const FACTS = [
    {
        title: 'Use the reader app you like',
        body: 'Reader apps that sync over the Google Reader API connect to this server, each with its own app password.',
    },
    {
        title: "One record of what you've read",
        body: 'Your feeds, folders, read articles and stars are the same in every reader.',
    },
    {
        title: 'Accounts by invitation',
        body: "There's no sign-up. Whoever runs this server creates the accounts, so ask them for yours.",
    },
];

export default function Landing() {
    return (
        <main className="grid min-h-screen grid-rows-[1fr_auto] bg-bg font-ui text-ink">
            <div className="grid place-items-center px-6 pt-16 pb-12 text-center">
                <div>
                    <h1>
                        <Wordmark className="imprint text-[clamp(5rem,20vw,13.5rem)] [-webkit-text-stroke:0]" />
                    </h1>
                    <p className="mx-auto mt-[clamp(1.5rem,4vw,3rem)] max-w-[40rem] text-[clamp(1.125rem,2vw,1.375rem)] leading-[1.45] text-balance">
                        <span className="sm:block">A Google Reader API compatible feed server. </span>
                        <span className="text-muted sm:block">
                            Mark an article read in one reader, and it's read in the rest.
                        </span>
                    </p>
                    <Link
                        href="/app/login"
                        className="mt-9 inline-flex h-12 items-center rounded-full border border-accent bg-accent px-8 text-[16px] font-semibold text-accent-ink hover:opacity-90"
                    >
                        Sign in
                    </Link>
                </div>
            </div>

            <dl className="mx-auto grid w-full max-w-[66rem] gap-x-12 gap-y-6 border-t border-rule px-6 pt-8 pb-12 sm:grid-cols-3">
                {FACTS.map(({ title, body }) => (
                    <div key={title}>
                        <dt className="text-[15px] font-semibold">{title}</dt>
                        <dd className="mt-1 text-[15px] leading-[1.55] text-pretty text-muted">{body}</dd>
                    </div>
                ))}
            </dl>
        </main>
    );
}
