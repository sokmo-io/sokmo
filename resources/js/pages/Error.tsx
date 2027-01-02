import { router } from '@inertiajs/react';
import { useState } from 'react';

import { CopyButton } from '@/components/Actions';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { EmptyArt } from '@/components/illustrations';
import type { ErrorPageProps } from '@/types/pages';
import type { Team } from '@/types/shared';

interface ErrorCopy {
    title: string;
    body: string;
}

function copyFor(status: number): ErrorCopy {
    switch (status) {
        case 404:
            return {
                title: 'Page not found',
                body: 'Check the address in case the page has moved or no longer exists.',
            };
        case 403:
            return {
                title: 'You don’t have access to this page',
                body: 'Ask an owner or admin if you need access to this page.',
            };
        case 419:
            return {
                title: 'Session expired',
                body: 'Go back and refresh the form before trying again.',
            };
        case 429:
            return {
                title: 'Too many requests',
                body: 'Wait a moment before trying again.',
            };
        case 503:
            return {
                title: 'Down for maintenance',
                body: 'The panel will be back once the update finishes.',
            };
        default:
            return {
                title: 'Something went wrong',
                body: 'Please try again in a moment.',
            };
    }
}

export default function Error(props: ErrorPageProps | { other_team: Team }) {
    if ('other_team' in props) return <SwitchTeam team={props.other_team} />;
    const { error, request_id } = props;
    const code = error.status;
    const copy = copyFor(code);

    return (
        <AuthFrame aside={false} panel={false}>
            <section className="flex flex-col items-center gap-5 text-center">
                <EmptyArt name={code >= 500 ? 'server-error' : 'not-found'} />
                <div className="flex max-w-[44ch] flex-col gap-1.5">
                    <p className="nums text-[12px] text-fg-subtle">Error {code}</p>
                    <h1 className="text-[21px] leading-snug font-semibold tracking-[-0.015em] text-balance text-fg">
                        {copy.title}
                    </h1>
                    <p className="text-[13px] leading-relaxed text-pretty text-fg-muted">{copy.body}</p>
                </div>
                <Button href="/">Back to the overview</Button>
            </section>
            {request_id && code >= 500 && <RequestId id={request_id} />}
        </AuthFrame>
    );
}

/** The id of the request that failed, to quote when reporting it: it finds the log line. */
function RequestId({ id }: { id: string }) {
    return (
        <div className="mx-auto flex w-full max-w-md flex-col gap-1.5">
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

function SwitchTeam({ team }: { team: Team }) {
    const [busy, setBusy] = useState(false);
    function switchTeam() {
        const link = location.pathname + location.search + location.hash;
        let switched = false;
        setBusy(true);
        router.post(
            `/teams/${team.id}/switch`,
            {},
            {
                replace: true,
                onSuccess: ({ props }) => {
                    switched = props.team?.id === team.id;
                },
                // A visit before the end would stop this one, and other tabs would not hear of the switch.
                onFinish: () => {
                    setBusy(false);
                    if (switched) router.visit(link);
                },
            },
        );
    }
    return (
        <AuthFrame aside={false}>
            <section className="flex min-w-0 flex-col items-center gap-5 text-center">
                <h1 className="text-display text-balance [overflow-wrap:anywhere]">
                    This page is in another of your teams
                </h1>
                <p className="text-ui text-fg-muted">
                    Switch to <strong className="text-fg [overflow-wrap:anywhere]">{team.name}</strong> to open it. Your
                    other tabs switch too.
                </p>
                <Button className="max-w-full" loading={busy} loadingText="Switching teams" onClick={switchTeam}>
                    <span className="block max-w-[min(60vw,32rem)] truncate">Switch to {team.name}</span>
                </Button>
                <Button href="/" variant="invisible">
                    Back to the overview
                </Button>
            </section>
        </AuthFrame>
    );
}
