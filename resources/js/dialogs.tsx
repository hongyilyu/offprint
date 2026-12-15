import { useForm } from '@inertiajs/react';
import { type FormEvent, useRef } from 'react';

import { focusArticles } from './focus';
import { describeStatus, FETCHING } from './format';
import { folderNamed, isFailing } from './library';
import type { Subscription } from './types';
import { Button, BUTTON, Destructive, FIELD, FolderInput, FormError, LABEL, Modal, PRIMARY } from './ui';

/** A write that opens another page opens it afresh, as a link does, so the stream page's dialog closes with it
 * and a renamed folder's page doesn't open Folder settings again. A refused write keeps the dialog, its errors
 * and the scroll. */
const ELSEWHERE = {
    preserveState: 'errors',
    preserveScroll: 'errors',
    // Once the new page and the closing dialog have settled.
    onSuccess: () => requestAnimationFrame(focusArticles),
} as const;

/** Fetch one feed now. The server answers once the fetch is done, and the library then says how it went. */
export function useFetchNow(feedId: number) {
    // No fields: the refusal arrives under `refresh`.
    const form = useForm<Record<string, never>>({});

    return {
        fetching: form.processing,
        refused: form.errors.refresh,
        fetch: () => {
            form.clearErrors();
            form.post(`/app/subscriptions/${feedId}/refresh`, { only: ['library'], preserveScroll: true });
        },
    };
}

export function SubscribeDialog({ folders, onClose }: { folders: string[]; onClose: () => void }) {
    const form = useForm({ url: '', folder: '' });
    const address = useRef<HTMLInputElement>(null);

    function submit(event: FormEvent) {
        event.preventDefault();
        form.transform(({ url, folder }) => ({ url, folder: folderNamed(folders, folder) }));
        form.post('/app/subscriptions', {
            ...ELSEWHERE,
            onSuccess: () => {
                onClose();
                ELSEWHERE.onSuccess();
            },
        });
    }

    return (
        <Modal title="Subscribe to a feed" onClose={onClose} busy={form.processing} initialFocus={address}>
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
                        onChange={(folder) => form.setData('folder', folder)}
                        invalid={'folder' in form.errors}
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
    const unsubscribe = useForm({});
    const fetchNow = useFetchNow(feed.feed_id);
    const name = useRef<HTMLInputElement>(null);
    const address = `/app/subscriptions/${feed.feed_id}`;

    const title = edits.data.title ?? feed.title;
    const folder = edits.data.folder ?? feed.folder ?? '';
    const chosenFolder = folderNamed(folders, folder);
    const changes: { title?: string | null; folder?: string | null } = {};
    // An emptied name gives the feed its publisher's title back.
    if (edits.data.title !== null && title.trim() !== feed.title) changes.title = title.trim() || null;
    if (edits.data.folder !== null && chosenFolder !== feed.folder) changes.folder = chosenFolder;
    const savable = Object.keys(changes).length > 0 && !edits.processing;

    function save(event: FormEvent) {
        event.preventDefault();
        edits.transform(() => changes);
        edits.patch(address, { only: ['library'], preserveScroll: true, onSuccess: onClose });
    }

    return (
        <Modal
            title="Feed settings"
            onClose={onClose}
            busy={edits.processing || unsubscribe.processing}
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
                            onChange={(typed) => edits.setData('folder', typed)}
                            invalid={'folder' in edits.errors}
                        />
                    </label>
                </div>
                <div className={LABEL}>
                    Address
                    <span className="text-[14px] font-normal break-all text-ink select-all">{feed.url}</span>
                </div>
                <p role="status" className={isFailing(feed) ? 'text-alert' : 'text-muted'}>
                    {fetchNow.fetching ? FETCHING : (fetchNow.refused ?? describeStatus(feed.status))}
                </p>
                <FormError>{edits.processing ? null : (edits.errors.title ?? edits.errors.folder)}</FormError>

                <div className="flex flex-wrap items-center gap-2 border-t border-rule pt-4">
                    <Destructive
                        label="Unsubscribe"
                        question="Unsubscribe from this feed?"
                        action="Unsubscribe"
                        busy={unsubscribe.processing}
                        onConfirm={() => unsubscribe.delete(address, ELSEWHERE)}
                    >
                        <Button
                            className={`${BUTTON} ml-auto`}
                            unavailable={fetchNow.fetching}
                            onClick={fetchNow.fetch}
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

    function save(event: FormEvent) {
        event.preventDefault();
        rename.patch(address, ELSEWHERE);
    }

    return (
        <Modal
            title="Folder settings"
            onClose={onClose}
            busy={rename.processing || remove.processing}
            initialFocus={field}
        >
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
                    <Destructive
                        label="Remove folder"
                        question={
                            feedCount === 0
                                ? 'Remove this empty folder?'
                                : `Remove this folder? ${kept}, without a folder.`
                        }
                        action="Remove folder"
                        busy={remove.processing}
                        onConfirm={() => remove.delete(address, ELSEWHERE)}
                        className="mr-auto"
                    >
                        <Button
                            type="submit"
                            className={PRIMARY}
                            unavailable={rename.processing || rename.data.name.trim() === name}
                        >
                            Rename folder
                        </Button>
                    </Destructive>
                </div>
            </form>
        </Modal>
    );
}
