import '../css/app.css';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

function Placeholder() {
    return (
        <main>
            <h1>offprint</h1>
            <p>
                The web interface is being rebuilt. Native clients such as NetNewsWire and Newsboat sign in with an app
                password.
            </p>
        </main>
    );
}

const root = document.getElementById('app');

if (root) {
    createRoot(root).render(
        <StrictMode>
            <Placeholder />
        </StrictMode>,
    );
}
