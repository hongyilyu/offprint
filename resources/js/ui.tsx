import { Link } from '@inertiajs/react';
import { type ComponentProps, type ReactNode, type RefObject, useEffect, useId, useRef } from 'react';

const BASE =
    'inline-flex h-8 shrink-0 items-center justify-center rounded-md text-[13px] font-medium whitespace-nowrap aria-disabled:cursor-default aria-disabled:opacity-45';
const CONTROL = `${BASE} px-3`;
export const BUTTON = `${CONTROL} border border-rule bg-surface hover:bg-wash aria-disabled:hover:bg-surface`;
/** A square button holding only a glyph. Name it with `aria-label`. */
export const ICON = `${BASE} w-8 border border-rule bg-surface hover:bg-wash aria-disabled:hover:bg-surface`;
export const PRIMARY = `${CONTROL} border border-accent bg-accent text-accent-ink hover:opacity-90`;
export const QUIET = `${CONTROL} text-muted hover:bg-wash hover:text-ink`;
export const DANGER = `${BUTTON} text-alert`;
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
                    onClick={() => option.value !== value && onChange(option.value)}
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

/** A dialog over the page, closed by its Close button or Escape. `initialFocus` is the field to start in. */
export function Modal({
    title,
    onClose,
    initialFocus,
    children,
}: {
    title: string;
    onClose: () => void;
    initialFocus?: RefObject<HTMLElement | null>;
    children: ReactNode;
}) {
    const dialog = useRef<HTMLDialogElement>(null);
    const heading = useId();
    useEffect(() => {
        dialog.current?.showModal();
        initialFocus?.current?.focus();
    }, [initialFocus]);

    return (
        // The backdrop's colour is a literal because `bg-black/40` builds to one that reads a variable, which
        // Chrome before 122 and Safari before 17.4 can't read on a backdrop.
        <dialog
            ref={dialog}
            aria-labelledby={heading}
            onClose={onClose}
            className="m-auto max-h-[calc(100dvh-2rem)] w-[min(34rem,calc(100vw-2rem))] overflow-y-auto rounded-xl border border-rule bg-surface p-5 font-ui text-[14px] text-ink shadow-[0_16px_48px_rgb(0_0_0/0.22)] backdrop:bg-[#0006]"
        >
            <div className="mb-4 flex items-start justify-between gap-4">
                <h2 id={heading} className="text-[17px] leading-tight font-semibold wrap-anywhere">
                    {title}
                </h2>
                <button type="button" className={QUIET} onClick={() => dialog.current?.close()}>
                    Close
                </button>
            </div>
            {children}
        </dialog>
    );
}

/** A folder's name, typed or picked from the folders the account has. A new name makes a new folder, and an
 * empty field means no folder. Give it a name with a wrapping label. */
export function FolderInput({ folders, ...input }: ComponentProps<'input'> & { folders: string[] }) {
    const list = useId();

    return (
        <>
            <input {...input} list={list} placeholder="No folder" className={FIELD} />
            <datalist id={list}>
                {folders.map((folder) => (
                    <option key={folder} value={folder} />
                ))}
            </datalist>
        </>
    );
}

export function FormError({ children }: { children: ReactNode }) {
    return (
        <p role="alert" className="text-[13px] text-alert empty:hidden">
            {children}
        </p>
    );
}

/** An address that leads nowhere: mistyped, or a feed or folder that is gone, here or in a native reader. */
export function NotFound() {
    return (
        <PageMessage
            title="There's no page here"
            action={
                <Link href="/app" className={BUTTON}>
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
