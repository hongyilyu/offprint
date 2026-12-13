import { type FormEvent, useRef, useState } from 'react';

import { errorMessage, refusedField, type Subscription, type SubscriptionChange } from './api';
import { describeStatus, FETCHING } from './format';
import { folderNamed, isFailing } from './library';
import {
    useChangeSubscription,
    useDeleteFolder,
    useRefreshFeed,
    useRenameFolder,
    useSubscribe,
    useUnsubscribe,
} from './queries';
import { Button, BUTTON, Destructive, FIELD, FolderInput, FormError, LABEL, Modal, PRIMARY } from './ui';

/** The failure of whichever of a dialog's requests was made last. */
function latestFailure(...requests: { error: Error | null; submittedAt: number }[]): Error | null {
    return requests.filter(({ error }) => error).toSorted((a, b) => b.submittedAt - a.submittedAt)[0]?.error ?? null;
}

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
    const address = useRef<HTMLInputElement>(null);
    const ready = url.trim() !== '' && !subscribe.isPending;

    function submit(event: FormEvent) {
        event.preventDefault();
        if (!ready) return;
        subscribe.mutate(
            { url: url.trim(), folder: folderNamed(folders, folder) },
            { onSuccess: (subscribed) => onSubscribed(subscribed.feed_id) },
        );
    }

    return (
        <Modal title="Subscribe to a feed" onClose={onClose} busy={subscribe.isPending} initialFocus={address}>
            <form noValidate onSubmit={submit} className="grid gap-3">
                <label className={LABEL}>
                    Feed address
                    <input
                        ref={address}
                        type="url"
                        inputMode="url"
                        placeholder="https://example.org/feed.xml"
                        value={url}
                        aria-invalid={refusedField(subscribe.error, 'url')}
                        onChange={(event) => setUrl(event.currentTarget.value)}
                        className={FIELD}
                    />
                </label>
                <label className={LABEL}>
                    Folder, if you want one
                    <FolderInput
                        folders={folders}
                        value={folder}
                        onChange={setFolder}
                        invalid={refusedField(subscribe.error, 'folder')}
                    />
                </label>
                <FormError>{subscribe.error && errorMessage(subscribe.error, 'url', 'folder')}</FormError>
                <div className="flex justify-end">
                    <Button type="submit" className={PRIMARY} unavailable={!ready}>
                        {subscribe.isPending ? 'Subscribing' : 'Subscribe'}
                    </Button>
                </div>
            </form>
        </Modal>
    );
}

/** Rename a feed, move it to a folder, fetch it now, or unsubscribe. `onUnsubscribed` runs once it is gone.
 *
 * A field the user hasn't touched follows the feed, whose title and folder can change while the dialog is
 * open: a first fetch names it, and a native reader can move it. Only a field the user edited is saved. */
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
    const [editedTitle, setEditedTitle] = useState<string | null>(null);
    const [editedFolder, setEditedFolder] = useState<string | null>(null);
    const name = useRef<HTMLInputElement>(null);

    const title = editedTitle ?? feed.title;
    const folder = editedFolder ?? feed.folder ?? '';
    const changes: SubscriptionChange = {};
    // An emptied name gives the feed its publisher's title back.
    if (editedTitle !== null && title.trim() !== feed.title) changes.title = title.trim() || null;
    if (editedFolder !== null && folderNamed(folders, folder) !== feed.folder) {
        changes.folder = folderNamed(folders, folder);
    }
    const savable = Object.keys(changes).length > 0 && !change.isPending;
    const failure = latestFailure(change, refresh, unsubscribe);

    function save(event: FormEvent) {
        event.preventDefault();
        if (savable) change.mutate(changes, { onSuccess: onClose });
    }

    return (
        <Modal
            title="Feed settings"
            onClose={onClose}
            busy={change.isPending || unsubscribe.isPending}
            initialFocus={name}
        >
            <form noValidate onSubmit={save} className="grid gap-3">
                <div className="flex flex-wrap gap-3">
                    <label className={`${LABEL} min-w-0 flex-[3] basis-56`}>
                        Name
                        <input
                            ref={name}
                            value={title}
                            placeholder="The feed's own title"
                            aria-invalid={refusedField(change.error, 'title')}
                            onChange={(event) => setEditedTitle(event.currentTarget.value)}
                            className={FIELD}
                        />
                    </label>
                    <label className={`${LABEL} min-w-0 flex-[2] basis-40`}>
                        Folder
                        <FolderInput
                            folders={folders}
                            value={folder}
                            onChange={setEditedFolder}
                            invalid={refusedField(change.error, 'folder')}
                        />
                    </label>
                </div>
                <div className={LABEL}>
                    Address
                    <span className="text-[14px] font-normal break-all text-ink select-all">{feed.url}</span>
                </div>
                <p role="status" className={isFailing(feed) ? 'text-alert' : 'text-muted'}>
                    {refresh.isPending ? FETCHING : describeStatus(feed.status)}
                </p>
                <FormError>{failure && errorMessage(failure, 'title', 'folder')}</FormError>

                <div className="flex flex-wrap items-center gap-2 border-t border-rule pt-4">
                    <Destructive
                        label="Unsubscribe"
                        question="Unsubscribe from this feed?"
                        action="Unsubscribe"
                        busy={unsubscribe.isPending}
                        onConfirm={() => unsubscribe.mutate(undefined, { onSuccess: onUnsubscribed })}
                    >
                        <Button
                            className={`${BUTTON} ml-auto`}
                            unavailable={refresh.isPending}
                            onClick={() => refresh.mutate()}
                        >
                            Fetch now
                        </Button>
                        <Button type="submit" className={PRIMARY} unavailable={!savable}>
                            Save changes
                        </Button>
                    </Destructive>
                </div>
            </form>
        </Modal>
    );
}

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
    const field = useRef<HTMLInputElement>(null);
    const renamable = to.trim() !== '' && to.trim() !== name && !rename.isPending;
    const failure = latestFailure(rename, remove);
    const kept = feedCount === 1 ? 'Its feed stays' : `Its ${feedCount} feeds stay`;

    function save(event: FormEvent) {
        event.preventDefault();
        if (renamable) rename.mutate(to.trim(), { onSuccess: () => onRenamed(to.trim()) });
    }

    return (
        <Modal
            title="Folder settings"
            onClose={onClose}
            busy={rename.isPending || remove.isPending}
            initialFocus={field}
        >
            <form noValidate onSubmit={save} className="grid gap-3">
                <label className={LABEL}>
                    Name
                    <input
                        ref={field}
                        value={to}
                        aria-invalid={refusedField(rename.error, 'name')}
                        onChange={(event) => setTo(event.currentTarget.value)}
                        className={FIELD}
                    />
                </label>
                <FormError>{failure && errorMessage(failure, 'name')}</FormError>
                <div className="flex flex-wrap items-center gap-2 border-t border-rule pt-4">
                    <Destructive
                        label="Remove folder"
                        question={
                            feedCount === 0
                                ? 'Remove this empty folder?'
                                : `Remove this folder? ${kept}, without a folder.`
                        }
                        action="Remove folder"
                        busy={remove.isPending}
                        onConfirm={() => remove.mutate(undefined, { onSuccess: onRemoved })}
                        className="mr-auto"
                    >
                        <Button type="submit" className={PRIMARY} unavailable={!renamable}>
                            Rename folder
                        </Button>
                    </Destructive>
                </div>
            </form>
        </Modal>
    );
}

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
