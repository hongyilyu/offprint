import { getRouteApi, useRouter } from '@tanstack/react-router';
import { type FormEvent, useEffect, useState } from 'react';

import { errorMessage, refusedField } from '../api';
import { Wordmark } from '../marks';
import { useSignIn } from '../queries';
import { signedInAddress } from '../router';
import { useOtherAccountForgotten, useStartOver } from '../starting-over';
import { Button, FIELD, FormError, LABEL, PRIMARY } from '../ui';

const route = getRouteApi('/login');

export function LoginPage() {
    const router = useRouter();
    const search = route.useSearch();
    const signIn = useSignIn();
    const startOver = useStartOver();
    useOtherAccountForgotten();
    const [email, setEmail] = useState('');
    const [password, setPassword] = useState('');
    const [remember, setRemember] = useState(false);

    useEffect(() => {
        document.title = 'Sign in - offprint';
    }, []);

    // A sign-in that succeeded is still on its way: the reader's page is loading.
    const signingIn = signIn.isPending || signIn.isSuccess;

    function submit(event: FormEvent) {
        event.preventDefault();
        if (signingIn) return;
        signIn.mutate(
            { email, password, remember },
            { onSuccess: () => startOver(signedInAddress(router, search.redirect)) },
        );
    }

    return (
        <main className="grid min-h-screen place-items-center bg-bg px-4 font-ui text-[14px] text-ink">
            <form
                onSubmit={submit}
                className="grid w-full max-w-[22rem] gap-4 rounded-xl border border-rule bg-surface p-6"
            >
                <h1>
                    <Wordmark className="text-[2.1rem]" />
                    <span className="sr-only">: sign in</span>
                </h1>
                <label className={LABEL}>
                    Email
                    <input
                        type="text"
                        inputMode="email"
                        name="email"
                        autoComplete="username"
                        autoFocus
                        required
                        value={email}
                        aria-invalid={refusedField(signIn.error, 'email')}
                        onChange={(event) => setEmail(event.currentTarget.value)}
                        className={FIELD}
                    />
                </label>
                <label className={LABEL}>
                    Password
                    <input
                        type="password"
                        name="password"
                        autoComplete="current-password"
                        required
                        value={password}
                        aria-invalid={refusedField(signIn.error, 'password')}
                        onChange={(event) => setPassword(event.currentTarget.value)}
                        className={FIELD}
                    />
                </label>
                <label className="flex items-center gap-2">
                    <input
                        type="checkbox"
                        className="size-4 accent-accent"
                        checked={remember}
                        onChange={(event) => setRemember(event.currentTarget.checked)}
                    />
                    Keep me signed in
                </label>
                <FormError>{signIn.error && errorMessage(signIn.error, 'email', 'password')}</FormError>
                <Button type="submit" className={PRIMARY} unavailable={signingIn}>
                    {signingIn ? 'Signing in' : 'Sign in'}
                </Button>
            </form>
        </main>
    );
}
