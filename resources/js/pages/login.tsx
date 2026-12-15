import { Form, Head } from '@inertiajs/react';

import { Wordmark } from '../marks';
import { Button, FIELD, FormError, LABEL, PRIMARY } from '../ui';

export default function Login() {
    return (
        <main className="grid min-h-screen place-items-center bg-bg px-4 font-ui text-[14px] text-ink">
            <Head title="Sign in" />
            <Form
                action="/app/login"
                method="post"
                resetOnError={['password']}
                className="grid w-full max-w-[22rem] gap-4 rounded-xl border border-rule bg-surface p-6"
            >
                {({ errors, processing }) => (
                    <>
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
                                aria-invalid={'email' in errors}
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
                                aria-invalid={'password' in errors}
                                className={FIELD}
                            />
                        </label>
                        <label className="flex items-center gap-2">
                            <input type="checkbox" name="remember" className="size-4 accent-accent" />
                            Keep me signed in
                        </label>
                        <FormError>{errors.email ?? errors.password}</FormError>
                        <Button type="submit" className={PRIMARY} unavailable={processing}>
                            {processing ? 'Signing in' : 'Sign in'}
                        </Button>
                    </>
                )}
            </Form>
        </main>
    );
}
