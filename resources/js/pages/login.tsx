import { useMutation } from '@tanstack/react-query';
import { useRouteContext, useRouter, useSearch } from '@tanstack/react-router';
import { type FormEvent, useState } from 'react';

import { ApiError, api, errorMessage } from '../api';
import { useDocumentTitle } from '../document-title';

export function LoginPage() {
    const { redirect } = useSearch({ from: '/login' });
    const router = useRouter();
    const { accounts } = useRouteContext({ from: '/login' });
    const [email, setEmail] = useState('');
    const [password, setPassword] = useState('');
    const [remember, setRemember] = useState(true);
    useDocumentTitle('Sign in');

    const signIn = useMutation({
        mutationFn: api.signIn,
        onSuccess: async (session) => {
            accounts.signedIn(session);
            // An `href` takes the place of `to`, so the reader lands back on the page that needed a session.
            await router.navigate({ to: '/', href: isReaderPath(redirect) ? redirect : undefined, replace: true });
        },
    });

    function submit(event: FormEvent) {
        event.preventDefault();
        signIn.mutate({ email, password, remember });
    }

    const error = signIn.error;
    const message =
        error &&
        (error instanceof ApiError && error.status === 429
            ? tooManyAttempts(error)
            : errorMessage(error, 'email', 'password'));

    return (
        <main className="flex min-h-dvh items-center justify-center bg-paper px-6">
            <div className="w-full max-w-sm">
                <p className="font-serif text-2xl italic text-ink">offprint</p>
                <h1 className="mt-6 text-lg font-semibold text-ink">Sign in to read your feeds</h1>
                <form onSubmit={submit} className="mt-6 space-y-4" noValidate>
                    <div>
                        <label htmlFor="email" className="label">
                            Email
                        </label>
                        <input
                            id="email"
                            type="email"
                            autoComplete="username"
                            required
                            value={email}
                            onChange={(event) => setEmail(event.target.value)}
                            className="field mt-1 w-full"
                            aria-describedby={message ? 'sign-in-error' : undefined}
                        />
                    </div>
                    <div>
                        <label htmlFor="password" className="label">
                            Password
                        </label>
                        <input
                            id="password"
                            type="password"
                            autoComplete="current-password"
                            required
                            value={password}
                            onChange={(event) => setPassword(event.target.value)}
                            className="field mt-1 w-full"
                        />
                    </div>
                    <label className="flex items-center gap-2 text-sm text-ink">
                        <input
                            type="checkbox"
                            checked={remember}
                            onChange={(event) => setRemember(event.target.checked)}
                            className="size-4 accent-accent"
                        />
                        Keep me signed in on this device
                    </label>
                    {message && (
                        <p id="sign-in-error" role="alert" className="text-sm text-danger">
                            {message}
                        </p>
                    )}
                    <button type="submit" className="button w-full" disabled={signIn.isPending}>
                        {signIn.isPending ? 'Signing in…' : 'Sign in'}
                    </button>
                </form>
                <p className="mt-8 text-sm text-muted">
                    Native apps such as NetNewsWire and Newsboat sign in with an app password instead.
                </p>
            </div>
        </main>
    );
}

/** Only a page of this reader, never another site, so a crafted sign-in link can't send the reader away. */
function isReaderPath(path: string | undefined): path is string {
    return !!path && path.startsWith('/') && !path.startsWith('//') && !path.startsWith('/login');
}

function tooManyAttempts(error: ApiError): string {
    const wait = error.retryAfter ? ` Try again in ${error.retryAfter} seconds.` : ' Try again in a minute.';
    return `Too many sign-in attempts.${wait}`;
}
