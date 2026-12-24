import { Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { Button } from '@/components/Button';
import { OutputText } from '@/components/deploy/OutputText';
import { partName } from '@/components/icons/Chips';
import { tabHref } from '@/lib/serverParts';
import type { DatabaseKind, PublicId } from '@/types/models';
import type { StoppedDatabase } from '@/types/pages';
import type { NotStarted } from '@/types/shared';

type Failed = NotStarted | { problem: string };

/** Starting a database program that does not answer, and what came of it when it still does not. */
export function useStartDatabase(server: PublicId, before?: NotStarted | null) {
    const [busy, setBusy] = useState<DatabaseKind | null>(null);
    const [failed, setFailed] = useState<Failed | null>(before ?? null);
    function start(kind: DatabaseKind) {
        router.post(
            `/servers/${server}/databases/${kind}/start`,
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setBusy(kind);
                    setFailed(null);
                },
                onFlash: ({ not_started: said }) => said && setFailed(said),
                onError: ({ program }) => program && setFailed({ problem: program }),
                onFinish: () => setBusy(null),
            },
        );
    }
    return { busy, failed, start };
}

type Start = ReturnType<typeof useStartDatabase>;

export function StartButton({
    program: { kind, runs },
    primary = false,
    size,
    start: { busy, start },
}: {
    program: Pick<StoppedDatabase, 'kind' | 'runs'>;
    primary?: boolean;
    size?: 'sm' | 'md';
    start: Start;
}) {
    return (
        <Button
            size={size}
            variant={primary ? 'primary' : 'default'}
            loading={busy === kind}
            loadingText={runs ? 'Restarting' : 'Starting'}
            disabled={busy !== null && busy !== kind}
            onClick={() => start(kind)}
        >
            {runs ? 'Restart' : 'Start'} {partName(kind)}
        </Button>
    );
}

/** Why it did not start, in its own last words. */
export function StartFailed({ server, failed }: { server: PublicId; failed: Failed }) {
    if ('problem' in failed) {
        return (
            <p role="alert" className="text-ui text-danger-fg [overflow-wrap:anywhere]">
                {failed.problem}
            </p>
        );
    }
    const { kind, starting, log } = failed;
    const name = partName(kind);
    return (
        <div role="alert" className="flex min-w-0 flex-col gap-2 text-ui text-fg">
            <p>
                {starting
                    ? `${name} runs, but it does not answer yet. After a hard stop it repairs its data first, which can take some minutes.`
                    : `${name} did not start.${log.length > 0 ? ' Its log says:' : ''}`}
            </p>
            {log.length > 0 && (
                <pre
                    tabIndex={0}
                    aria-label={`The last lines of the log of ${name}`}
                    className="max-h-60 overflow-auto overscroll-contain rounded-md bg-code px-3 py-2.5 font-mono text-xs leading-relaxed whitespace-pre-wrap text-code-fg [overflow-wrap:anywhere]"
                >
                    <OutputText text={log.join('\n')} />
                </pre>
            )}
            <p>
                <Link
                    href={`${tabHref(server, 'logs')}?source=${kind === 'postgresql' ? 'postgresql' : 'mysql'}`}
                    className="tap-compact text-accent-fg hover:underline"
                >
                    Open its log
                </Link>
            </p>
        </div>
    );
}
