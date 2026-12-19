import { Link } from '@inertiajs/react';

import { Button } from '@/components/Button';
import { Logo } from '@/components/Logo';
import type { ErrorPageProps } from '@/types/pages';

interface ErrorCopy {
    title: string;
    body: string;
}

function copyFor(status: number): ErrorCopy {
    switch (status) {
        case 404:
            return {
                title: 'Page not found',
                body: 'The page you’re looking for doesn’t exist or has moved. Check the address, or go back to the overview.',
            };
        case 403:
            return {
                title: 'You don’t have access to this page',
                body: 'Your role on this team doesn’t allow this. Ask an owner or admin if you need access.',
            };
        case 419:
            return {
                title: 'Session expired',
                body: 'The form was open too long and its session expired. Go back, refresh, and try again.',
            };
        case 429:
            return {
                title: 'Too many requests',
                body: 'Too many requests in a short time. Wait a moment, then try again.',
            };
        case 503:
            return {
                title: 'Down for maintenance',
                body: 'The panel is being updated. It will be back in a moment.',
            };
        default:
            return {
                title: 'Something went wrong',
                body: 'An unexpected error happened on our side and was logged. Try again in a moment.',
            };
    }
}

export default function Error({ status, error }: ErrorPageProps) {
    const code = status ?? error?.status ?? 500;
    const copy = copyFor(code);

    return (
        <div className="flex min-h-dvh flex-col bg-canvas text-fg">
            <header className="flex h-14 items-center border-b border-line-muted px-4 sm:px-6">
                <Link href="/" className="flex h-10 items-center rounded-md px-1" aria-label="Sokmo, overview">
                    <Logo />
                </Link>
            </header>
            <main className="flex flex-auto flex-col items-center justify-center px-6 py-12 text-center">
                <p className="nums text-6xl font-semibold tracking-[-0.03em] text-fg-subtle sm:text-7xl">{code}</p>
                <h1 className="mt-4 max-w-lg text-2xl font-semibold tracking-[-0.015em] text-balance">{copy.title}</h1>
                <p className="mt-2 max-w-md text-sm leading-relaxed text-pretty text-fg-muted">{copy.body}</p>
                <Button href="/" variant="default" icon="home" className="mt-6">
                    Back to the overview
                </Button>
            </main>
        </div>
    );
}
