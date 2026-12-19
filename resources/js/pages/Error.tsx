import { Link } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { CopyButton } from '@/components/Actions';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { CommandPalette, openPalette, readRecents, useShortcutLabel } from '@/components/CommandPalette';
import { EmptyArt } from '@/components/illustrations';
import { Kbd } from '@/components/Kbd';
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

type Recent = ReturnType<typeof readRecents>[number];

export default function Error({ status, error, request_id }: ErrorPageProps) {
    const code = status ?? error?.status ?? 500;
    const copy = copyFor(code);
    const lost = code === 404;

    return (
        <AuthFrame aside={false} panel={false}>
            <div className="flex flex-col items-start gap-5">
                <EmptyArt name={code >= 500 ? 'server-error' : 'not-found'} className="-ml-2" />
                <div className="flex flex-col gap-2">
                    <p aria-hidden="true" className="lbl num">
                        error {code}
                    </p>
                    <h1 className="text-display text-balance">
                        <span className="sr-only">Error {code}: </span>
                        {copy.title}
                    </h1>
                    <p className="text-[13px] leading-relaxed text-pretty text-fg-muted">{copy.body}</p>
                </div>
                {request_id && code >= 500 && <RequestId id={request_id} />}
                <Button href="/" variant="default" icon="overview">
                    Back to the overview
                </Button>
                {lost && <JumpAnywhere />}
            </div>
            {lost && <CommandPalette />}
        </AuthFrame>
    );
}

/** The id of the request that failed, to quote when reporting it: it finds the log line. */
function RequestId({ id }: { id: string }) {
    return (
        <div className="flex w-full flex-col gap-1.5">
            <span className="lbl">Request ID, to quote if you report this</span>
            <div className="flex flex-wrap items-center gap-2">
                <code className="min-w-0 flex-[1_1_200px] rounded-md border border-line bg-panel px-3 py-[7px] font-mono text-[12px] leading-[18px] break-all text-fg">
                    {id}
                </code>
                <CopyButton value={id} label="Copy ID" />
            </div>
        </div>
    );
}

/** ⌘K, and the last three places this browser visited. Read after mount: they live in localStorage. */
function JumpAnywhere() {
    const shortcut = useShortcutLabel();
    const [recents, setRecents] = useState<Recent[]>([]);

    useEffect(() => {
        setRecents(readRecents().slice(0, 3));
    }, []);

    if (!shortcut && recents.length === 0) {
        return null;
    }

    return (
        <div className="flex w-full flex-col gap-3 border-t border-line pt-5">
            {shortcut && (
                <button
                    type="button"
                    onClick={() => openPalette()}
                    className="-mx-2 inline-flex items-center gap-1.5 self-start rounded-md px-2 py-1 text-[12.5px] text-fg-muted transition-colors duration-[120ms] hover:bg-hover hover:text-fg"
                >
                    <span className="pointer-coarse:hidden">Press</span>
                    <Kbd className="pointer-coarse:hidden">{shortcut}</Kbd>
                    <span className="pointer-coarse:hidden">to jump anywhere</span>
                    <span className="pointer-fine:hidden">Search to jump anywhere</span>
                </button>
            )}
            {recents.length > 0 && (
                <nav aria-labelledby="recents-title" className="flex flex-col gap-1">
                    <h2 id="recents-title" className="lbl pb-1">
                        You were recently on
                    </h2>
                    <ul className="-mx-2 flex flex-col">
                        {recents.map((item) => (
                            <li key={item.key}>
                                <Link
                                    href={item.href}
                                    className="flex min-h-9 items-baseline gap-2 rounded-md px-2 py-1.5 transition-colors duration-100 hover:bg-hover"
                                >
                                    <span className="truncate font-mono text-[12.5px] text-fg">{item.label}</span>
                                    {item.hint && (
                                        <span className="truncate font-mono text-[11px] text-fg-subtle">
                                            {item.hint}
                                        </span>
                                    )}
                                </Link>
                            </li>
                        ))}
                    </ul>
                </nav>
            )}
        </div>
    );
}
