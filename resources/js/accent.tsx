import { useState } from 'react';

/** The accent colours in app.css. Each is a full set of tokens under `[data-theme]`. */
const ACCENTS = [
    { id: 'blue', name: 'Blue' },
    { id: 'graphite', name: 'Graphite' },
    { id: 'orange', name: 'Orange' },
    { id: 'green', name: 'Green' },
];
const STORAGE_KEY = 'offprint-accent';

/** Colour the page with the accent this browser last chose, before anything is drawn. */
export function applyStoredAccent() {
    const stored = window.localStorage.getItem(STORAGE_KEY);
    document.documentElement.dataset.theme = ACCENTS.find((accent) => accent.id === stored)?.id ?? ACCENTS[0].id;
}

export function AccentPicker() {
    const [accent, setAccent] = useState(document.documentElement.dataset.theme);

    return (
        <div role="group" aria-label="Accent colour" className="flex items-center gap-0.5">
            {ACCENTS.map(({ id, name }) => (
                <button
                    key={id}
                    type="button"
                    title={`${name} accent`}
                    aria-label={`${name} accent`}
                    aria-pressed={id === accent}
                    onClick={() => {
                        document.documentElement.dataset.theme = id;
                        setAccent(id);
                        window.localStorage.setItem(STORAGE_KEY, id);
                    }}
                    className={`grid size-6 place-items-center rounded-full ${
                        id === accent ? 'ring-[1.5px] ring-ink ring-inset' : 'hover:bg-wash'
                    }`}
                >
                    {/* The swatch takes its colour from its own theme, so it is right in light and dark. */}
                    <span data-theme={id} className="size-3 rounded-full bg-accent" />
                </button>
            ))}
        </div>
    );
}
