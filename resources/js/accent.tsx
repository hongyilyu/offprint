import { useState } from 'react';

/** The accent colours in app.css. Each is a full set of tokens under `[data-theme]`. */
const ACCENTS = [
    { id: 'blue', name: 'Blue' },
    { id: 'graphite', name: 'Graphite' },
    { id: 'orange', name: 'Orange' },
    { id: 'green', name: 'Green' },
];
const STORAGE_KEY = 'offprint-accent';

// A browser can refuse storage outright, by a privacy setting or in some private windows. The accent then
// lasts for the visit.
function storedAccent(): string {
    try {
        const stored = window.localStorage.getItem(STORAGE_KEY);
        return ACCENTS.find((accent) => accent.id === stored)?.id ?? ACCENTS[0].id;
    } catch {
        return ACCENTS[0].id;
    }
}

function applyAccent(id: string) {
    document.documentElement.dataset.theme = id;
    try {
        window.localStorage.setItem(STORAGE_KEY, id);
    } catch {
        // Kept for this visit only.
    }
}

/** Colour the page with the accent this browser last chose, before anything is drawn. */
export function applyStoredAccent() {
    document.documentElement.dataset.theme = storedAccent();
}

export function AccentPicker() {
    // What the page wears, which is the stored accent unless this browser refuses storage.
    const [accent, setAccent] = useState(() => document.documentElement.dataset.theme ?? ACCENTS[0].id);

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
                        applyAccent(id);
                        setAccent(id);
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
