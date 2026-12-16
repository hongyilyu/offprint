export function Wordmark({ className = '' }: { className?: string }) {
    return (
        <span className={`wordmark ${className}`}>
            <span>off</span>print
        </span>
    );
}

export function Star({ filled }: { filled: boolean }) {
    return (
        <svg viewBox="0 0 20 20" aria-hidden="true" className="size-4">
            <path
                d="M10 2.2l2.4 5 5.4.7-4 3.8 1 5.4L10 14.5 5.2 17.1l1-5.4-4-3.8 5.4-.7z"
                fill={filled ? 'currentColor' : 'none'}
                stroke="currentColor"
                strokeWidth="1.4"
                strokeLinejoin="round"
            />
        </svg>
    );
}

export function Chevron({ open }: { open: boolean }) {
    return (
        <svg
            viewBox="0 0 16 16"
            aria-hidden="true"
            className={`size-3.5 transition-transform ${open ? 'rotate-90' : ''}`}
        >
            <path
                d="M6 3.5 10.5 8 6 12.5"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.6"
                strokeLinecap="round"
                strokeLinejoin="round"
            />
        </svg>
    );
}

export function RefreshGlyph({ spinning, className }: { spinning: boolean; className: string }) {
    return (
        <svg
            viewBox="0 0 16 16"
            aria-hidden="true"
            className={`${className} ${spinning ? 'motion-safe:animate-spin' : ''}`}
        >
            <path
                d="M13.25 8a5.25 5.25 0 1 1-1.54-3.71"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.6"
                strokeLinecap="round"
            />
            <path
                d="M12.25 1.75v2.9h-2.9"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.6"
                strokeLinecap="round"
                strokeLinejoin="round"
            />
        </svg>
    );
}
