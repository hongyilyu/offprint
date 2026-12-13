import '../css/app.css';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

const root = document.getElementById('app');

if (root) {
    createRoot(root).render(
        <StrictMode>
            <main className="p-8 font-sans">offprint</main>
        </StrictMode>,
    );
}
