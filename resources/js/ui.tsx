import { Autocomplete } from '@base-ui/react/autocomplete';
import { Dialog } from '@base-ui/react/dialog';
import { Link } from '@tanstack/react-router';
import { type ComponentProps, Fragment, type ReactNode, type RefObject, useEffect, useId, useState } from 'react';

import { sameFolderName } from './library';
import { useKeyboardHandOff } from './links';

const CONTROL =
    'inline-flex h-8 shrink-0 items-center justify-center rounded-md px-3 text-[13px] font-medium whitespace-nowrap disabled:opacity-45 aria-disabled:pointer-events-none aria-disabled:opacity-45';
export const BUTTON = `${CONTROL} border border-rule bg-surface hover:bg-wash`;
export const PRIMARY = `${CONTROL} border border-accent bg-accent text-accent-ink hover:opacity-90`;
export const QUIET = `${CONTROL} text-muted hover:bg-wash hover:text-ink`;
const DANGER = `${BUTTON} text-alert`;
const DESTROY = `${CONTROL} border border-alert bg-alert text-surface hover:opacity-90`;
export const FIELD =
    'h-8 w-full rounded-md border border-field bg-surface px-2.5 text-[14px] font-normal text-ink placeholder:text-muted hover:border-muted focus:border-accent aria-[invalid=true]:border-alert';
export const LABEL = 'grid gap-1 text-[12px] font-medium text-muted';

/** A button that keeps the keyboard's focus while it can't be used. `disabled` would drop the focus to the
 * page the moment the button's own press made it busy. */
export function Button({
    unavailable = false,
    onClick,
    ...props
}: ComponentProps<'button'> & { unavailable?: boolean }) {
    return (
        <button
            type="button"
            {...props}
            aria-disabled={unavailable || undefined}
            onClick={(event) => (unavailable ? event.preventDefault() : onClick?.(event))}
        />
    );
}

export function Segmented<Value extends string>({
    label,
    options,
    value,
    onChange,
}: {
    label: string;
    options: { value: Value; label: string }[];
    value: Value;
    onChange: (value: Value) => void;
}) {
    return (
        <div role="group" aria-label={label} className="inline-flex h-8 shrink-0 rounded-md bg-wash p-0.5">
            {options.map((option) => (
                <button
                    key={option.value}
                    type="button"
                    aria-pressed={option.value === value}
                    onClick={() => onChange(option.value)}
                    className={`rounded-[5px] px-2.5 text-[13px] font-medium ${
                        option.value === value
                            ? 'bg-surface text-ink shadow-[0_1px_2px_rgb(0_0_0/0.12)]'
                            : 'text-muted hover:text-ink'
                    }`}
                >
                    {option.label}
                </button>
            ))}
        </div>
    );
}

/** A dialog over the page. While `busy`, it stays open: what follows its request, such as opening another
 * page, is done by the form inside it. `initialFocus` is the field to start in. */
export function Modal({
    title,
    onClose,
    busy = false,
    initialFocus,
    children,
}: {
    title: string;
    onClose: () => void;
    busy?: boolean;
    initialFocus?: RefObject<HTMLElement | null>;
    children: ReactNode;
}) {
    return (
        <Dialog.Root open onOpenChange={(open) => !open && !busy && onClose()}>
            <Dialog.Portal>
                <Dialog.Backdrop className="fixed inset-0 bg-black/40" />
                <Dialog.Popup
                    initialFocus={initialFocus}
                    className="fixed top-1/2 left-1/2 max-h-[calc(100dvh-2rem)] w-[min(34rem,calc(100vw-2rem))] -translate-x-1/2 -translate-y-1/2 overflow-y-auto rounded-xl border border-rule bg-surface p-5 font-ui text-[14px] text-ink shadow-[0_16px_48px_rgb(0_0_0/0.22)]"
                >
                    <div className="mb-4 flex items-start justify-between gap-4">
                        <Dialog.Title className="text-[17px] leading-tight font-semibold wrap-anywhere">
                            {title}
                        </Dialog.Title>
                        <Dialog.Close className={QUIET} aria-disabled={busy || undefined}>
                            Close
                        </Dialog.Close>
                    </div>
                    {children}
                </Dialog.Popup>
            </Dialog.Portal>
        </Dialog.Root>
    );
}

/** A folder's name, typed or picked from the folders the account has. A new name makes a new folder, and an
 * empty field means no folder. Give it a name with a wrapping label. */
export function FolderInput({
    folders,
    value,
    onChange,
    invalid,
}: {
    folders: string[];
    value: string;
    onChange: (value: string) => void;
    invalid: boolean;
}) {
    const [open, setOpen] = useState(false);
    const { contains } = Autocomplete.useFilter();
    // With nothing but the typed name to suggest there is no list to show, and an open list covers the form's
    // buttons and hides the rest of the form from assistive technology.
    const suggests = folders.some((folder) => contains(folder, value.trim()) && !sameFolderName(folder, value));

    return (
        <Autocomplete.Root
            items={folders}
            value={value}
            onValueChange={onChange}
            open={open && suggests}
            onOpenChange={setOpen}
            openOnInputClick
        >
            <Autocomplete.Input placeholder="No folder" aria-invalid={invalid} className={FIELD} />
            <Autocomplete.Portal>
                <Autocomplete.Positioner sideOffset={4} className="z-10 outline-hidden">
                    <Autocomplete.Popup className="w-(--anchor-width) rounded-md border border-rule bg-surface font-ui text-[14px] text-ink shadow-[0_8px_24px_rgb(0_0_0/0.16)]">
                        <Autocomplete.List className="max-h-60 overflow-y-auto py-1">
                            {(folder: string) => (
                                <Autocomplete.Item
                                    key={folder}
                                    value={folder}
                                    className="cursor-default truncate px-2.5 py-1.5 select-none data-highlighted:bg-selected"
                                >
                                    {folder}
                                </Autocomplete.Item>
                            )}
                        </Autocomplete.List>
                    </Autocomplete.Popup>
                </Autocomplete.Positioner>
            </Autocomplete.Portal>
        </Autocomplete.Root>
    );
}

export function FormError({ children }: { children: ReactNode }) {
    return (
        <p role="alert" className="text-[13px] text-alert empty:hidden">
            {children}
        </p>
    );
}

/** A destructive button that asks before it acts. The question takes the place of `children`, the other
 * controls in the row. Focus starts on Cancel, which reads the question, and Cancel hands it back. */
export function Destructive({
    label,
    question,
    action,
    busy,
    onConfirm,
    className = '',
    children,
}: {
    label: string;
    question: string;
    action: string;
    busy: boolean;
    onConfirm: () => void;
    className?: string;
    children: ReactNode;
}) {
    const [asking, setAsking] = useState<'no' | 'yes' | 'cancelled'>('no');
    const questionId = useId();

    // The two rows are keyed apart so that no control of one is reused as a control of the other. A reused
    // Cancel would not take the keyboard.
    if (asking !== 'yes') {
        return (
            <Fragment key="idle">
                <button
                    type="button"
                    autoFocus={asking === 'cancelled'}
                    className={`${DANGER} ${className}`}
                    onClick={() => setAsking('yes')}
                >
                    {label}
                </button>
                {children}
            </Fragment>
        );
    }

    return (
        <Fragment key="asking">
            <span id={questionId} className="mr-auto">
                {question}
            </span>
            <Button
                autoFocus
                aria-describedby={questionId}
                className={BUTTON}
                unavailable={busy}
                onClick={() => setAsking('cancelled')}
            >
                Cancel
            </Button>
            {/* The question took the form's submit button away, and a form without one submits itself when
                Enter is pressed in its only field. An unusable submit button stops that. */}
            <button type="submit" disabled hidden />
            <Button className={DESTROY} unavailable={busy} onClick={onConfirm}>
                {action}
            </Button>
        </Fragment>
    );
}

/** A line at the top of the articles that stays until it is dismissed. An `alert` is read out when it appears. A
 * `status` that is there when the page loads would not be, so it takes the keyboard once, which reads it by
 * the name its text gives it. When it goes while it holds the keyboard, the keyboard goes to the articles. */
export function Notice({
    role,
    onDismiss,
    children,
}: {
    role: 'alert' | 'status';
    onDismiss: () => void;
    children: ReactNode;
}) {
    const notice = useKeyboardHandOff<HTMLDivElement>();
    const text = useId();
    useEffect(() => {
        if (role === 'status') notice.current?.focus();
    }, [role, notice]);

    return (
        <div
            ref={notice}
            role={role}
            aria-labelledby={text}
            tabIndex={-1}
            className={`flex items-center gap-3 border-b px-5 py-2 focus:outline-none ${
                role === 'alert' ? 'border-alert/25 bg-alert-wash text-alert' : 'border-rule bg-wash'
            }`}
        >
            <span id={text} className="min-w-0 flex-1 wrap-anywhere">
                {children}
            </span>
            <button type="button" className={BUTTON} onClick={onDismiss}>
                Dismiss
            </button>
        </div>
    );
}

/** An address that leads nowhere: mistyped, or a feed or folder that is gone, here or in a native reader. */
export function NotFound() {
    return (
        <PageMessage
            title="There's no page here"
            action={
                <Link to="/" className={BUTTON}>
                    Go to all articles
                </Link>
            }
        >
            The address may be mistyped, or the feed or folder may be gone.
        </PageMessage>
    );
}

/** A page that has only something to say and one thing to do about it. */
export function PageMessage({ title, children, action }: { title: string; children: ReactNode; action: ReactNode }) {
    return (
        <div className="mx-auto max-w-[46rem] px-5 pt-8 font-ui text-[14px] text-ink">
            <h1 className="text-[24px] leading-tight font-semibold tracking-[-0.015em]">{title}</h1>
            <div className="mt-1 mb-5 text-muted">{children}</div>
            {action}
        </div>
    );
}
