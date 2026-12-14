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
