import { useQuery } from '@tanstack/react-query';
import { Link } from '@tanstack/react-router';
import { type FormEvent, type MouseEvent, useEffect, useRef, useState } from 'react';

import { ApiError, type Folder, type Subscription, type SubscriptionChange, api, errorMessage } from '../api';
import { useDocumentTitle } from '../document-title';
import { FeedStatusLine } from '../feed-status';
import { foldersQuery, subscriptionsQuery, useLibraryChange } from '../queries';

export function SubscriptionsPage() {
    const subscriptions = useQuery(subscriptionsQuery);
    const folders = useQuery(foldersQuery);
    const heading = useRef<HTMLHeadingElement>(null);
    const [announcement, setAnnouncement] = useState('');
    useDocumentTitle('Manage feeds');

    useEffect(() => {
        heading.current?.focus();
    }, []);

    return (
        <div className="mx-auto max-w-3xl px-4 py-8 sm:px-8">
            <h1 ref={heading} tabIndex={-1} className="text-2xl font-semibold focus:outline-none">
                Manage feeds
            </h1>

            <section aria-labelledby="add-feed" className="mt-8">
                <h2 id="add-feed" className="text-lg font-semibold">
                    Add a feed
                </h2>
                <AddFeed />
            </section>

            <p role="status" className="mt-4 min-h-5 text-sm text-muted">
                {announcement}
            </p>

            <section aria-labelledby="feeds" className="mt-8">
                <h2 id="feeds" tabIndex={-1} className="text-lg font-semibold focus:outline-none">
                    Feeds
                </h2>
                {subscriptions.isPending && <p className="mt-4 text-muted">Loading your feeds…</p>}
                {subscriptions.isError && (
                    <p role="alert" className="mt-4 text-danger">
                        Your feeds couldn't load: {subscriptions.error.message}
                    </p>
                )}
                {subscriptions.data?.length === 0 && (
                    <p className="mt-4 text-muted">You don't follow any feeds yet. Add one above.</p>
                )}
                <ul className="mt-4 divide-y divide-rule border-y border-rule">
                    {subscriptions.data?.map((subscription) => (
                        <SubscriptionRow
                            key={subscription.feed_id}
                            subscription={subscription}
                            announce={setAnnouncement}
                        />
                    ))}
                </ul>
            </section>

            <section aria-labelledby="folders" className="mt-12">
                <h2 id="folders" tabIndex={-1} className="text-lg font-semibold focus:outline-none">
                    Folders
                </h2>
                {folders.data?.length === 0 && (
                    <p className="mt-4 text-muted">No folders yet. Give a feed a folder name to create one.</p>
                )}
                <ul className="mt-4 divide-y divide-rule border-y border-rule">
                    {folders.data?.map((folder) => (
                        <FolderRow key={folder.name} folder={folder} announce={setAnnouncement} />
                    ))}
                </ul>
            </section>
            <FolderNames folders={folders.data ?? []} />
        </div>
    );
}

function AddFeed() {
    const [url, setUrl] = useState('');
    const [folder, setFolder] = useState('');
    const subscribe = useLibraryChange(api.subscribe);
    const error = subscribe.error;

    function submit(event: FormEvent) {
        event.preventDefault();
        subscribe.mutate(
            { url, folder: folder.trim() || null },
            {
                onSuccess: () => {
                    setUrl('');
                    setFolder('');
                },
            },
        );
    }

    return (
        <form onSubmit={submit} className="mt-4 grid gap-4 sm:grid-cols-[1fr_12rem_auto] sm:items-end" noValidate>
            <div>
                <label htmlFor="feed-url" className="label">
                    Feed address
                </label>
                <input
                    id="feed-url"
                    type="url"
                    inputMode="url"
                    required
                    placeholder="https://example.com/feed.xml"
                    value={url}
                    onChange={(event) => setUrl(event.target.value)}
                    className="field mt-1 w-full"
                    aria-invalid={error instanceof ApiError && !!error.field('url')}
                    aria-describedby={error ? 'add-feed-error' : undefined}
                />
            </div>
            <div>
                <label htmlFor="feed-folder" className="label">
                    Folder <span className="font-normal text-muted">(optional)</span>
                </label>
                <input
                    id="feed-folder"
                    list="folder-names"
                    value={folder}
                    onChange={(event) => setFolder(event.target.value)}
                    className="field mt-1 w-full"
                />
            </div>
            <button type="submit" className="button" disabled={subscribe.isPending || !url.trim()}>
                {subscribe.isPending ? 'Subscribing…' : 'Subscribe'}
            </button>
            {error && (
                <p id="add-feed-error" role="alert" className="text-sm text-danger sm:col-span-3">
                    {errorMessage(error, 'url', 'folder')}
                </p>
            )}
            {subscribe.isSuccess && (
                <p role="status" className="text-sm text-ink sm:col-span-3">
                    Subscribed.{' '}
                    <Link to="/feeds/$feedId" params={{ feedId: subscribe.data.feed_id }} className="link">
                        Open the feed
                    </Link>
                    . Its articles appear after the first fetch, within a minute or so.
                </p>
            )}
        </form>
    );
}

// The inputs hold only what the reader typed, `null` showing the saved value, so a save or a background
// reload shows what the server keeps, and only a field the reader edited is sent...
function SubscriptionRow({ subscription, announce }: { subscription: Subscription; announce: Announce }) {
    const [title, setTitle] = useState<string | null>(null);
    const [folder, setFolder] = useState<string | null>(null);
    const name = useRef<HTMLInputElement>(null);
    const change = useLibraryChange((input: SubscriptionChange) => api.changeSubscription(subscription.feed_id, input));
    const unsubscribe = useLibraryChange(() => api.unsubscribe(subscription.feed_id));
    const error = change.error ?? unsubscribe.error;
    const id = `feed-${subscription.feed_id}`;

    function save(event: FormEvent) {
        event.preventDefault();
        const input: SubscriptionChange = {};
        if (title?.trim() && title.trim() !== subscription.title) input.title = title.trim();
        if (folder !== null && folder !== (subscription.folder ?? '')) input.folder = folder.trim() || null;
        if (Object.keys(input).length === 0) return;

        change.mutate(input, {
            onSuccess: () => {
                setTitle(null);
                setFolder(null);
                name.current?.focus();
                announce('Saved.');
            },
        });
    }

    function remove(event: MouseEvent<HTMLButtonElement>) {
        if (!window.confirm(`Unsubscribe from ${subscription.title}? Your stars in it stay if you subscribe again.`)) {
            return;
        }
        const row = event.currentTarget.closest('li');
        unsubscribe.mutate(undefined, {
            onSuccess: () => {
                focusAfterRemoval(row, 'feeds');
                announce('Removed.');
            },
        });
    }

    return (
        <li className="py-4">
            <form
                onSubmit={save}
                className="grid gap-3 sm:grid-cols-[1fr_12rem_auto] sm:items-end"
                aria-label={subscription.title}
            >
                <div>
                    <label htmlFor={`${id}-title`} className="label">
                        Name
                    </label>
                    <input
                        id={`${id}-title`}
                        ref={name}
                        value={title ?? subscription.title}
                        onChange={(event) => setTitle(event.target.value)}
                        className="field mt-1 w-full"
                    />
                </div>
                <div>
                    <label htmlFor={`${id}-folder`} className="label">
                        Folder
                    </label>
                    <input
                        id={`${id}-folder`}
                        list="folder-names"
                        value={folder ?? subscription.folder ?? ''}
                        placeholder="No folder"
                        onChange={(event) => setFolder(event.target.value)}
                        className="field mt-1 w-full"
                    />
                </div>
                <div className="flex gap-2">
                    <button type="submit" className="button-quiet" disabled={change.isPending}>
                        Save
                    </button>
                    <button
                        type="button"
                        className="button-quiet text-danger"
                        onClick={remove}
                        disabled={unsubscribe.isPending}
                    >
                        Unsubscribe
                    </button>
                </div>
            </form>
            <p className="mt-2 break-all text-xs text-muted">{subscription.url}</p>
            <FeedStatusLine status={subscription.status} className="mt-1 text-xs" />
            {error && (
                <p role="alert" className="mt-2 text-sm text-danger">
                    {errorMessage(error, 'title', 'folder')}
                </p>
            )}
        </li>
    );
}

function FolderRow({ folder, announce }: { folder: Folder; announce: Announce }) {
    const [name, setName] = useState(folder.name);
    const rename = useLibraryChange((to: string) => api.renameFolder(folder.name, to));
    const remove = useLibraryChange(() => api.deleteFolder(folder.name));
    const error = rename.error ?? remove.error;
    const id = folderInputId(folder.name);

    function save(event: FormEvent) {
        event.preventDefault();
        const to = name.trim();
        if (!to || to === folder.name) return;

        // The renamed folder's row is a new one, there once the folders have loaded again...
        rename.mutate(to, {
            onSuccess: () => {
                requestAnimationFrame(() => document.getElementById(folderInputId(to))?.focus());
                announce('Renamed.');
            },
        });
    }

    function destroy(event: MouseEvent<HTMLButtonElement>) {
        if (!window.confirm(`Delete the folder ${folder.name}? Its feeds stay, without a folder.`)) return;
        const row = event.currentTarget.closest('li');
        remove.mutate(undefined, {
            onSuccess: () => {
                focusAfterRemoval(row, 'folders');
                announce('Removed.');
            },
        });
    }

    return (
        <li className="py-4">
            <form onSubmit={save} className="flex flex-wrap items-end gap-3" aria-label={`Folder ${folder.name}`}>
                <div className="min-w-48 flex-1">
                    <label htmlFor={id} className="label">
                        Folder name
                    </label>
                    <input
                        id={id}
                        value={name}
                        onChange={(event) => setName(event.target.value)}
                        className="field mt-1 w-full"
                    />
                </div>
                <button type="submit" className="button-quiet" disabled={rename.isPending}>
                    Rename
                </button>
                <button
                    type="button"
                    className="button-quiet text-danger"
                    onClick={destroy}
                    disabled={remove.isPending}
                >
                    Delete
                </button>
            </form>
            {error && (
                <p role="alert" className="mt-2 text-sm text-danger">
                    {errorMessage(error, 'name')}
                </p>
            )}
        </li>
    );
}

function FolderNames({ folders }: { folders: Folder[] }) {
    return (
        <datalist id="folder-names">
            {folders.map((folder) => (
                <option key={folder.name} value={folder.name} />
            ))}
        </datalist>
    );
}

type Announce = (message: string) => void;

/** After a row's removal, focus the next row's first field, or the previous one's, or the list's heading. */
function focusAfterRemoval(row: HTMLLIElement | null, headingId: string) {
    const neighbor = row?.nextElementSibling ?? row?.previousElementSibling;
    const field = neighbor?.querySelector('input') ?? document.getElementById(headingId);
    field?.focus();
}

function folderInputId(name: string): string {
    return `folder-${encodeURIComponent(name)}`;
}
