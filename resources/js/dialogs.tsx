import { router, useForm, useHttp, usePage } from '@inertiajs/react';
import { type FormEvent, useEffect, useRef, useState } from 'react';
import { flushSync } from 'react-dom';

import { focusArticles } from './focus';
import { ago, describeStatus, FETCHING } from './format';
import { isFailing } from './library';
import type { AppPassword, IssuedAppPassword, Subscription } from './types';
import { Button, BUTTON, DANGER, FIELD, FolderInput, FormError, LABEL, Modal, PRIMARY } from './ui';

/** A write that opens another page opens it afresh, as a link does, so the stream page's dialog closes with it
 * and a renamed folder's page doesn't open Folder settings again. A refused write keeps the dialog, its errors
 * and the scroll. */
const ELSEWHERE = {
    preserveState: 'errors',
    preserveScroll: 'errors',
    onSuccess: focusArticles,
} as const;

export function SubscribeDialog({ folders, onClose }: { folders: string[]; onClose: () => void }) {
    const form = useForm({ url: '', folder: '' });
    const address = useRef<HTMLInputElement>(null);

    function submit(event: FormEvent) {
        event.preventDefault();
        form.transform(({ url, folder }) => ({ url, folder: folder.trim() || null }));
        form.post('/app/subscriptions', {
            ...ELSEWHERE,
            onSuccess: () => {
                // An open modal dialog keeps the articles inert, so it goes before they take the keyboard.
                flushSync(onClose);
                focusArticles();
            },
        });
    }

    return (
        <Modal title="Subscribe to a feed" onClose={onClose} initialFocus={address}>
            <form noValidate onSubmit={submit} className="grid gap-3">
                <label className={LABEL}>
                    Feed address
                    <input
                        ref={address}
                        type="url"
                        inputMode="url"
                        placeholder="https://example.org/feed.xml"
                        value={form.data.url}
                        aria-invalid={'url' in form.errors}
                        onChange={(event) => form.setData('url', event.currentTarget.value)}
                        className={FIELD}
                    />
                </label>
                <label className={LABEL}>
                    Folder, if you want one
                    <FolderInput
                        folders={folders}
                        value={form.data.folder}
                        aria-invalid={'folder' in form.errors}
                        onChange={(event) => form.setData('folder', event.currentTarget.value)}
                    />
                </label>
                <FormError>{form.processing ? null : (form.errors.url ?? form.errors.folder)}</FormError>
                <div className="flex justify-end">
                    <Button type="submit" className={PRIMARY} unavailable={form.processing}>
                        {form.processing ? 'Subscribing' : 'Subscribe'}
                    </Button>
                </div>
            </form>
        </Modal>
    );
}

/** Rename a feed, move it to a folder, fetch it now, or unsubscribe.
 *
 * A field the user hasn't touched follows the feed, whose title and folder can change while the dialog is
 * open: a first fetch names it, and a native reader can move it. Only a field the user edited is saved. */
export function FeedSettingsDialog({
    feed,
    folders,
    onClose,
}: {
    feed: Subscription;
    folders: string[];
    onClose: () => void;
}) {
    const edits = useForm<{ title: string | null; folder: string | null }>({ title: null, folder: null });
    // The server answers a fetch once it is done, or after about 10 seconds, and the library then says where the
    // feed stands.
    const fetchNow = useForm({});
    const unsubscribe = useForm({});
    const name = useRef<HTMLInputElement>(null);
    const address = `/app/subscriptions/${feed.feed_id}`;

    const title = edits.data.title ?? feed.title;
    const folder = edits.data.folder ?? feed.folder ?? '';
    const chosenFolder = folder.trim() || null;
    const changes: { title?: string | null; folder?: string | null } = {};
    // An emptied name gives the feed its publisher's title back.
    if (edits.data.title !== null && title.trim() !== feed.title) changes.title = title.trim() || null;
    if (edits.data.folder !== null && chosenFolder !== feed.folder) changes.folder = chosenFolder;
    const savable = Object.keys(changes).length > 0 && !edits.processing && !unsubscribe.processing;

    function save(event: FormEvent) {
        event.preventDefault();
        if (!savable) return;
        edits.transform(() => changes);
        edits.patch(address, { only: ['library'], preserveScroll: true, onSuccess: onClose });
    }

    return (
        <Modal title="Feed settings" onClose={onClose} initialFocus={name}>
            <form noValidate onSubmit={save} className="grid gap-3">
                <div className="flex flex-wrap gap-3">
                    <label className={`${LABEL} min-w-0 flex-[3] basis-56`}>
                        Name
                        <input
                            ref={name}
                            value={title}
                            placeholder="The feed's own title"
                            aria-invalid={'title' in edits.errors}
                            onChange={(event) => edits.setData('title', event.currentTarget.value)}
                            className={FIELD}
                        />
                    </label>
                    <label className={`${LABEL} min-w-0 flex-[2] basis-40`}>
                        Folder
                        <FolderInput
                            folders={folders}
                            value={folder}
                            aria-invalid={'folder' in edits.errors}
                            onChange={(event) => edits.setData('folder', event.currentTarget.value)}
                        />
                    </label>
                </div>
                <div className={LABEL}>
                    Address
                    <span className="text-[14px] font-normal break-all text-ink select-all">{feed.url}</span>
                </div>
                <p role="status" className={!fetchNow.processing && isFailing(feed) ? 'text-alert' : 'text-muted'}>
                    {fetchNow.processing ? FETCHING : describeStatus(feed.status)}
                </p>
                <FormError>{edits.processing ? null : (edits.errors.title ?? edits.errors.folder)}</FormError>

                <div className="flex flex-wrap items-center gap-2 border-t border-rule pt-4">
                    <Button
                        className={DANGER}
                        unavailable={unsubscribe.processing}
                        onClick={() =>
                            window.confirm('Unsubscribe from this feed?') && unsubscribe.delete(address, ELSEWHERE)
                        }
                    >
                        Unsubscribe
                    </Button>
                    <Button
                        className={`${BUTTON} ml-auto`}
                        unavailable={fetchNow.processing || unsubscribe.processing}
                        onClick={() => fetchNow.post(`${address}/refresh`, { only: ['library'], preserveScroll: true })}
                    >
                        Fetch now
                    </Button>
                    <Button type="submit" className={PRIMARY} unavailable={!savable}>
                        Save changes
                    </Button>
                </div>
            </form>
        </Modal>
    );
}

export function FolderSettingsDialog({
    name,
    feedCount,
    onClose,
}: {
    name: string;
    feedCount: number;
    onClose: () => void;
}) {
    const rename = useForm({ name });
    const remove = useForm({});
    const field = useRef<HTMLInputElement>(null);
    const address = `/app/folders/${encodeURIComponent(name)}`;
    const kept = feedCount === 1 ? 'Its feed stays' : `Its ${feedCount} feeds stay`;
    const question = feedCount === 0 ? 'Remove this empty folder?' : `Remove this folder? ${kept}, without a folder.`;
    const renamable = !rename.processing && !remove.processing && rename.data.name.trim() !== name;

    function save(event: FormEvent) {
        event.preventDefault();
        if (!renamable) return;
        rename.patch(address, ELSEWHERE);
    }

    return (
        <Modal title="Folder settings" onClose={onClose} initialFocus={field}>
            <form noValidate onSubmit={save} className="grid gap-3">
                <label className={LABEL}>
                    Name
                    <input
                        ref={field}
                        value={rename.data.name}
                        aria-invalid={'name' in rename.errors}
                        onChange={(event) => rename.setData('name', event.currentTarget.value)}
                        className={FIELD}
                    />
                </label>
                <FormError>{rename.processing ? null : rename.errors.name}</FormError>
                <div className="flex flex-wrap items-center gap-2 border-t border-rule pt-4">
                    <Button
                        className={`${DANGER} mr-auto`}
                        unavailable={remove.processing || rename.processing}
                        onClick={() => window.confirm(question) && remove.delete(address, ELSEWHERE)}
                    >
                        Remove folder
                    </Button>
                    <Button type="submit" className={PRIMARY} unavailable={!renamable}>
                        Rename folder
                    </Button>
                </div>
            </form>
        </Modal>
    );
}

/** Reader connection details, one-click app password generation, and revoking existing app passwords. */
export function SetupDialog({ email, onClose }: { email: string; onClose: () => void }) {
    const appPasswords = usePage().props.app_passwords;
    const create = useHttp<{ label: string }, IssuedAppPassword>({ label: '' });
    const [issued, setIssued] = useState<IssuedAppPassword | null>(null);
    const [copyState, setCopyState] = useState<'idle' | 'copied' | 'failed'>('idle');
    const [revokingId, setRevokingId] = useState<number | null>(null);
    const generateButton = useRef<HTMLButtonElement>(null);
    const busy = create.processing || revokingId !== null;
    const canCopy = typeof navigator !== 'undefined' && typeof navigator.clipboard?.writeText === 'function';

    useEffect(() => {
        router.reload({ only: ['app_passwords'] });
    }, []);

    useEffect(() => {
        if (copyState === 'idle') return;
        const timer = window.setTimeout(() => setCopyState('idle'), 2000);
        return () => window.clearTimeout(timer);
    }, [copyState]);

    function generate(event: FormEvent) {
        event.preventDefault();
        if (busy) return;
        create.transform(({ label }) => ({ label: label.trim() || null }));
        void create
            .post('/app/app-passwords', {
                onSuccess: (response) => {
                    setIssued(response);
                    setCopyState('idle');
                    create.reset('label');
                    router.reload({ only: ['app_passwords'] });
                },
                onHttpException: (response) => {
                    const location = response.headers['x-inertia-location'];
                    if (response.status === 409 && location) {
                        window.location.href = location;
                    } else if (response.status === 401) {
                        window.location.href = '/app/login';
                    } else {
                        create.setError('label', 'Could not generate an app password. Please try again.');
                    }
                },
                onNetworkError: () => {
                    create.setError('label', 'Could not reach the server. Please try again.');
                },
            })
            .catch(() => {});
    }

    function copySecret() {
        if (!issued || !canCopy) return;
        void navigator.clipboard.writeText(issued.secret).then(
            () => setCopyState('copied'),
            () => setCopyState('failed'),
        );
    }

    function revoke(password: AppPassword) {
        if (busy) return;
        if (!window.confirm(`Revoke "${password.label}"? Any reader signed in with it will stop syncing.`)) return;
        router.delete(`/app/app-passwords/${password.id}`, {
            only: ['app_passwords'],
            preserveScroll: true,
            preserveState: true,
            onStart: () => setRevokingId(password.id),
            onFinish: () => setRevokingId(null),
            onSuccess: () => {
                setIssued((current) => (current?.id === password.id ? null : current));
                generateButton.current?.focus();
            },
        });
    }

    const copyLabel = copyState === 'copied' ? 'Copied' : copyState === 'failed' ? 'Copy failed' : 'Copy';

    return (
        <Modal title="Set up a reader" onClose={onClose} initialFocus={generateButton}>
            <p className="mb-4 text-muted">
                Articles are read in NetNewsWire or Newsboat. Add a FreshRSS account there with these details.
            </p>
            <dl className="grid grid-cols-[auto_minmax(0,1fr)] items-baseline gap-x-4 gap-y-2">
                <dt className="text-muted">Server</dt>
                <dd className="break-all select-all">{window.location.origin}</dd>
                <dt className="text-muted">Username</dt>
                <dd className="break-all select-all">{email}</dd>
                <dt className="text-muted">Password</dt>
                <dd>
                    {issued ? (
                        <div className="flex flex-wrap items-center gap-2">
                            <code className="rounded bg-wash px-2 py-1 font-mono text-[13px] break-all text-ink select-all">
                                {issued.secret}
                            </code>
                            {canCopy && (
                                <button type="button" className={BUTTON} onClick={copySecret}>
                                    {copyLabel}
                                </button>
                            )}
                        </div>
                    ) : (
                        <span className="text-muted">An app password, one for each reader.</span>
                    )}
                    <p role="status" className="mt-1.5 text-[13px] text-muted empty:hidden">
                        {issued ? `Issued as “${issued.label}”. Shown once. Copy it into your reader now.` : null}
                    </p>
                </dd>
            </dl>

            <form noValidate onSubmit={generate} className="mt-4 grid gap-2 border-t border-rule pt-4">
                <div className="flex flex-wrap items-end gap-2">
                    <label className={`${LABEL} min-w-0 flex-1 basis-48`}>
                        Label (optional)
                        <input
                            value={create.data.label}
                            placeholder="e.g. NetNewsWire"
                            aria-invalid={'label' in create.errors}
                            onChange={(event) => create.setData('label', event.currentTarget.value)}
                            className={FIELD}
                        />
                    </label>
                    <Button ref={generateButton} type="submit" className={PRIMARY} unavailable={busy}>
                        {create.processing ? 'Generating' : 'Generate app password'}
                    </Button>
                </div>
                <FormError>{create.processing ? null : create.errors.label}</FormError>
            </form>

            {appPasswords === undefined ? (
                <p className="mt-4 border-t border-rule pt-4 text-muted">Loading app passwords.</p>
            ) : (
                appPasswords.length > 0 && (
                    <div className="mt-4 border-t border-rule pt-4">
                        <h3 className="mb-2 text-[12px] font-medium text-muted">App passwords</h3>
                        <ul className="divide-y divide-rule">
                            {appPasswords.map((password) => (
                                <li
                                    key={password.id}
                                    className="flex items-center justify-between gap-3 py-2 first:pt-0 last:pb-0"
                                >
                                    <div className="min-w-0">
                                        <div className="truncate font-medium">{password.label}</div>
                                        <div className="text-[12px] text-muted">Created {ago(password.created_at)}</div>
                                    </div>
                                    <Button
                                        className={DANGER}
                                        aria-label={`Revoke ${password.label}`}
                                        unavailable={busy}
                                        onClick={() => revoke(password)}
                                    >
                                        {revokingId === password.id ? 'Revoking' : 'Revoke'}
                                    </Button>
                                </li>
                            ))}
                        </ul>
                    </div>
                )
            )}
        </Modal>
    );
}
