import { Link } from '@inertiajs/react';

import { Scene } from '@/components/Art';
import { Button } from '@/components/Button';
import { OyenHead } from '@/components/OyenHead';
import type { SceneName } from '@/lib/oyen';
import type { ErrorPageProps } from '@/types/pages';

interface ErrorCopy {
    scene: SceneName;
    title: string;
    body: string;
}

function copyFor(status: number): ErrorCopy {
    switch (status) {
        case 404:
            return {
                scene: '404',
                title: 'Oyen knocked this page off the table',
                body: 'It wasn’t him. Probably. The page you wanted isn’t here.',
            };
        case 403:
            return {
                scene: 'rolled-back',
                title: 'You don’t have access to this page',
                body: 'Your role on this team doesn’t open this door. Ask an owner or admin if you need in.',
            };
        case 419:
            return {
                scene: 'all-up',
                title: 'This page fell asleep',
                body: 'The form sat open too long and its session expired. Go back, refresh, and try again.',
            };
        case 429:
            return {
                scene: 'deploying',
                title: 'Slow down a little',
                body: 'Too many requests in a short time. Give Oyen a moment, then try again.',
            };
        case 503:
            return {
                scene: 'provisioning',
                title: 'Down for maintenance',
                body: 'The panel is being updated. It will be back in a moment.',
            };
        default:
            return {
                scene: 'deploy-failed',
                title: 'Something broke on our side',
                body: 'Oyen saw it too and wrote it in the log. Try again in a moment.',
            };
    }
}

export default function Error({ status, error }: ErrorPageProps) {
    const code = status ?? error?.status ?? 500;
    const copy = copyFor(code);

    return (
        <div className="flex min-h-dvh flex-col bg-canvas text-fg">
            <header className="flex h-14 items-center border-b border-line-muted px-4 sm:px-6">
                <Link href="/" className="flex h-10 items-center gap-2 rounded-md px-1" aria-label="Sokmo, overview">
                    <OyenHead size={22} alert={code >= 500} />
                    <span className="text-[15px] font-semibold tracking-[-0.01em]">sokmo</span>
                </Link>
            </header>
            <main className="flex flex-auto flex-col items-center justify-center px-6 py-12 text-center">
                <Scene name={copy.scene} alt="" priority className="h-40 w-auto sm:h-48" />
                <p className="nums mt-6 font-mono text-sm text-fg-muted">Error {code}</p>
                <h1 className="mt-1 max-w-lg text-2xl font-semibold tracking-[-0.015em] text-balance">{copy.title}</h1>
                <p className="mt-2 max-w-md text-sm leading-relaxed text-pretty text-fg-muted">{copy.body}</p>
                <Button href="/" variant="default" icon="home" className="mt-6">
                    Back to the overview
                </Button>
            </main>
        </div>
    );
}
