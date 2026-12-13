import { type FormEvent, useState } from 'react';

import { errorMessage, type Subscription, type SubscriptionChange } from './api';
import { describeStatus } from './format';
import {
    useChangeSubscription,
    useDeleteFolder,
    useRefreshFeed,
    useRenameFolder,
    useSubscribe,
    useUnsubscribe,
} from './queries';
import { BUTTON, DANGER, FIELD, FolderInput, FormError, LABEL, Modal, PRIMARY } from './ui';

const TEXT_FIELD = `${FIELD} w-full font-normal text-ink`;

export function SubscribeDialog({
    folders,
    onClose,
    onSubscribed,
}: {
    folders: string[];
    onClose: () => void;
    onSubscribed: (feedId: number) => void;
}) {
    const subscribe = useSubscribe();
    const [url, setUrl] = useState('');
    const [folder, setFolder] = useState('');

    function submit(event: FormEvent) {
        event.preventDefault();
        subscribe.mutate(
            { url: url.trim(), folder: folder.trim() || null },
            { onSuccess: (subscribed) => onSubscribed(subscribed.feed_id) },
        );
    }

    return (
        <Modal title="Subscribe to a feed" onClose={onClose}>
            <form noValidate onSubmit={submit} className="grid gap-3">
                <label className={LABEL}>
                    Feed address
                    <input
                        type="url"
                        inputMode="url"
                        autoFocus
                        placeholder="https://example.org/feed.xml"
                        value={url}
                        aria-invalid={subscribe.error !== null}
                        onChange={(event) => setUrl(event.currentTarget.value)}
                        className={TEXT_FIELD}
                    />
                </label>
                <label className={LABEL}>
                    Folder, if you want one
                    <FolderInput folders={folders} value={folder} onChange={setFolder} />
                </label>
                <FormError>{subscribe.error && errorMessage(subscribe.error, 'url', 'folder')}</FormError>
                <div className="flex justify-end">
                    <button type="submit" className={PRIMARY} disabled={subscribe.isPending || url.trim() === ''}>
                        {subscribe.isPending ? 'Subscribing' : 'Subscribe'}
                    </button>
                </div>
            </form>
        </Modal>
    );
}

/** Rename a feed, move it to a folder, fetch it now, or unsubscribe. `onUnsubscribed` runs once it is gone. */
export function FeedSettingsDialog({
    feed,
    folders,
    onClose,
    onUnsubscribed,
}: {
    feed: Subscription;
    folders: string[];
    onClose: () => void;
    onUnsubscribed: () => void;
}) {
    const change = useChangeSubscription(feed.feed_id);
    const refresh = useRefreshFeed(feed.feed_id);
    const unsubscribe = useUnsubscribe(feed.feed_id);
    const [title, setTitle] = useState(feed.title);
    const [folder, setFolder] = useState(feed.folder ?? '');
    const [confirming, setConfirming] = useState(false);

    const changes: SubscriptionChange = {};
    if (title.trim() !== feed.title) changes.title = title.trim();
    if (folder.trim() !== (feed.folder ?? '')) changes.folder = folder.trim() || null;
    const changed = Object.keys(changes).length > 0;
    const failure = change.error ?? refresh.error ?? unsubscribe.error;

    function save(event: FormEvent) {
        event.preventDefault();
        change.mutate(changes, { onSuccess: onClose });
    }

    return (
        <Modal title="Feed settings" onClose={onClose}>
            <form noValidate onSubmit={save} className="grid gap-3">
                <div className="flex flex-wrap gap-3">
                    <label className={`${LABEL} min-w-0 flex-[3] basis-56`}>
                        Name
                        <input
                            value={title}
                            aria-invalid={change.error !== null}
                            onChange={(event) => setTitle(event.currentTarget.value)}
                            className={TEXT_FIELD}
                        />
                    </label>
                    <label className={`${LABEL} min-w-0 flex-[2] basis-40`}>
                        Folder
                        <FolderInput folders={folders} value={folder} onChange={setFolder} />
                    </label>
                </div>
                <div className={LABEL}>
                    Address
                    <span className="text-[14px] font-normal break-all text-ink select-all">{feed.url}</span>
                </div>
                <p className={feed.status.state === 'failing' ? 'text-alert' : 'text-muted'}>
                    {refresh.isPending ? 'Fetching now.' : describeStatus(feed.status)}
                </p>
                <FormError>{failure && errorMessage(failure, 'title', 'folder')}</FormError>

                <div className="flex flex-wrap items-center gap-2 border-t border-rule pt-4">
                    {confirming ? (
                        <>
                            <span className="mr-auto">Unsubscribe from this feed?</span>
                            <button type="button" className={BUTTON} onClick={() => setConfirming(false)}>
                                Cancel
                            </button>
                            <button
                                type="button"
                                className={PRIMARY}
                                disabled={unsubscribe.isPending}
                                onClick={() => unsubscribe.mutate(undefined, { onSuccess: onUnsubscribed })}
                            >
                                Unsubscribe
                            </button>
                        </>
                    ) : (
                        <>
                            <button type="button" className={DANGER} onClick={() => setConfirming(true)}>
                                Unsubscribe
                            </button>
                            <button
                                type="button"
                                className={`${BUTTON} ml-auto`}
                                disabled={refresh.isPending}
                                onClick={() => refresh.mutate()}
                            >
                                Fetch now
                            </button>
                            <button
                                type="submit"
                                className={PRIMARY}
                                disabled={!changed || title.trim() === '' || change.isPending}
                            >
                                Save changes
                            </button>
                        </>
                    )}
                </div>
            </form>
        </Modal>
    );
}

/** Rename a folder or remove it. Removing it keeps its feeds. */
export function FolderSettingsDialog({
    name,
    feedCount,
    onClose,
    onRenamed,
    onRemoved,
}: {
    name: string;
    feedCount: number;
    onClose: () => void;
    onRenamed: (to: string) => void;
    onRemoved: () => void;
}) {
    const rename = useRenameFolder(name);
    const remove = useDeleteFolder(name);
    const [to, setTo] = useState(name);
    const failure = rename.error ?? remove.error;

    function save(event: FormEvent) {
        event.preventDefault();
        rename.mutate(to.trim(), { onSuccess: () => onRenamed(to.trim()) });
    }

    return (
        <Modal title="Folder settings" onClose={onClose}>
            <form noValidate onSubmit={save} className="grid gap-3">
                <label className={LABEL}>
                    Name
                    <input
                        value={to}
                        aria-invalid={rename.error !== null}
                        onChange={(event) => setTo(event.currentTarget.value)}
                        className={TEXT_FIELD}
                    />
                </label>
                <FormError>{failure && errorMessage(failure, 'name')}</FormError>
                <p className="text-[13px] text-muted">
                    {feedCount === 0
                        ? 'This folder is empty.'
                        : `Removing the folder keeps its ${feedCount === 1 ? 'feed' : `${feedCount} feeds`}, without a folder.`}
                </p>
                <div className="flex flex-wrap items-center gap-2 border-t border-rule pt-4">
                    <button
                        type="button"
                        className={`${DANGER} mr-auto`}
                        disabled={remove.isPending}
                        onClick={() => remove.mutate(undefined, { onSuccess: onRemoved })}
                    >
                        Remove folder
                    </button>
                    <button
                        type="submit"
                        className={PRIMARY}
                        disabled={to.trim() === '' || to.trim() === name || rename.isPending}
                    >
                        Rename folder
                    </button>
                </div>
            </form>
        </Modal>
    );
}

/** What to type into NetNewsWire or Newsboat to read this account's articles. */
export function SetupDialog({ email, onClose }: { email: string; onClose: () => void }) {
    return (
        <Modal title="Set up a reader" onClose={onClose}>
            <p className="mb-4 text-muted">
                Articles are read in NetNewsWire or Newsboat. Add a FreshRSS account there with these details.
            </p>
            <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2">
                <dt className="text-muted">Server</dt>
                <dd className="break-all select-all">{window.location.origin}</dd>
                <dt className="text-muted">Username</dt>
                <dd className="break-all select-all">{email}</dd>
                <dt className="text-muted">Password</dt>
                <dd>An app password. Whoever runs this server issues one for each reader.</dd>
            </dl>
        </Modal>
    );
}
