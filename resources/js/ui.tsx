import { Autocomplete } from '@base-ui/react/autocomplete';
import { Dialog } from '@base-ui/react/dialog';
import { type ReactNode, useState } from 'react';

/** The few controls every page shares. */

const CONTROL =
    'inline-flex h-8 shrink-0 items-center justify-center rounded-md px-3 text-[13px] font-medium whitespace-nowrap';
export const BUTTON = `${CONTROL} border border-rule bg-surface hover:bg-wash disabled:opacity-45`;
export const PRIMARY = `${CONTROL} border border-accent bg-accent text-accent-ink hover:opacity-90 disabled:opacity-45`;
export const QUIET = `${CONTROL} text-muted hover:bg-wash hover:text-ink disabled:opacity-45`;
export const DANGER = `${BUTTON} text-alert`;
export const FIELD =
    'h-8 rounded-md border border-rule bg-surface px-2.5 text-[14px] placeholder:text-muted hover:border-muted focus:border-accent aria-[invalid=true]:border-alert';
export const LABEL = 'grid gap-1 text-[12px] font-medium text-muted';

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

/** A dialog over the page. Escape, the Close button and a click outside it all close it. */
export function Modal({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
    return (
        <Dialog.Root open onOpenChange={(open) => !open && onClose()}>
            <Dialog.Portal>
                <Dialog.Backdrop className="fixed inset-0 bg-black/40" />
                <Dialog.Popup className="fixed top-1/2 left-1/2 max-h-[calc(100dvh-2rem)] w-[min(34rem,calc(100vw-2rem))] -translate-x-1/2 -translate-y-1/2 overflow-y-auto rounded-xl border border-rule bg-surface p-5 font-ui text-[14px] text-ink shadow-[0_16px_48px_rgb(0_0_0/0.22)]">
                    <div className="mb-4 flex items-start justify-between gap-4">
                        <Dialog.Title className="text-[17px] leading-tight font-semibold">{title}</Dialog.Title>
                        <Dialog.Close className={QUIET}>Close</Dialog.Close>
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
    invalid = false,
}: {
    folders: string[];
    value: string;
    onChange: (value: string) => void;
    invalid?: boolean;
}) {
    const [open, setOpen] = useState(false);
    const typed = value.trim().toLowerCase();
    // With nothing to suggest there is no list to show, and an open list hides the rest of the form from
    // assistive technology.
    const suggests = folders.some((folder) => folder.toLowerCase().includes(typed));

    return (
        <Autocomplete.Root
            items={folders}
            value={value}
            onValueChange={onChange}
            open={open && suggests}
            onOpenChange={setOpen}
            openOnInputClick
        >
            <Autocomplete.Input
                placeholder="No folder"
                aria-invalid={invalid}
                className={`${FIELD} w-full font-normal text-ink`}
            />
            <Autocomplete.Portal>
                <Autocomplete.Positioner sideOffset={4} className="z-10 outline-hidden">
                    <Autocomplete.Popup className="w-(--anchor-width) rounded-md border border-rule bg-surface font-ui text-[14px] text-ink shadow-[0_8px_24px_rgb(0_0_0/0.16)]">
                        <Autocomplete.List className="max-h-60 overflow-y-auto py-1">
                            {(folder: string) => (
                                <Autocomplete.Item
                                    key={folder}
                                    value={folder}
                                    className="cursor-default px-2.5 py-1.5 select-none data-highlighted:bg-selected"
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

/** What a form says when the server refuses it. */
export function FormError({ children }: { children: ReactNode }) {
    return (
        <p role="alert" className="text-[13px] text-alert empty:hidden">
            {children}
        </p>
    );
}
