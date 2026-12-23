import type { ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Icon } from '@/components/Icon';
import { StatusChip } from '@/components/SettingsNav';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { shortSha } from '@/lib/format';
import type { DeploymentRow, SiteDetail } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

interface RollbackDialogProps {
    site: SiteDetail;
    /** Null: closed. */
    target: SiteShowPageProps['rollback_target'];
    /** The deploy that brought the live release, when the page knows it. */
    live?: DeploymentRow;
    busy: boolean;
    close: () => void;
    restore: () => void;
}

/** Shows the release that serves and the one that comes back, and what a rollback does not touch. */
export function RollbackDialog({ site, target, live, busy, close, restore }: RollbackDialogProps) {
    const number = (id: number | null | undefined) => (id && site.repeated_releases?.includes(id) ? ` #${id}` : '');
    return (
        <Dialog
            open={target !== null}
            locked={busy}
            onClose={close}
            title={<span className="[overflow-wrap:anywhere]">Roll {site.name} back?</span>}
            description={site.domain}
            className="w-[min(600px,calc(100vw-2rem))]"
        >
            {target && (
                <div className="grid gap-4 text-ui">
                    <div className="grid sm:grid-cols-[minmax(0,1fr)_2.75rem_minmax(0,1fr)]">
                        <ReleaseBox
                            title="Serving now"
                            sha={site.release_sha ? shortSha(site.release_sha) + number(target.live_id) : null}
                            message={live?.message}
                            note={live && <Time at={live.created_at} prefix="live since " />}
                        />
                        <Arrow />
                        <ReleaseBox
                            title="Comes back"
                            next
                            sha={shortSha(target.sha) + number(target.release_id)}
                            message={target.message}
                            note={target.built_with && `built with ${target.built_with}`}
                        />
                    </div>
                    <ul className="grid gap-x-4 gap-y-1.5 rounded-md border border-line bg-raised px-3 py-2.5 text-[12.5px] leading-[18px] text-fg-2 sm:grid-cols-2">
                        <Fact icon="restart">The app and its workers restart</Fact>
                        <Fact icon="database">The database keeps its migrations and data</Fact>
                    </ul>
                    <ActionBar cancel={close} busy={busy} focusCancel>
                        <Button variant="destructive" icon="rollback" loading={busy} onClick={restore}>
                            Roll back
                        </Button>
                    </ActionBar>
                </div>
            )}
        </Dialog>
    );
}

function ReleaseBox({
    title,
    sha,
    message,
    note,
    next = false,
}: {
    title: string;
    sha: string | null;
    message?: string;
    note?: ReactNode;
    /** The one that will serve. */
    next?: boolean;
}) {
    return (
        <section
            className={cn(
                'flex min-w-0 flex-col gap-1.5 rounded-md border px-3 py-3',
                next ? 'border-success-line bg-success-muted' : 'border-dashed border-line-strong',
            )}
        >
            <h3 className="flex min-h-5 items-center gap-2 text-[12.5px] leading-4 font-semibold text-fg">
                <Icon name="release" size={16} className="shrink-0 text-fg-2" />
                {title}
                {next && (
                    <span className="ml-auto inline-flex font-normal">
                        <StatusChip tone="ok">next</StatusChip>
                    </span>
                )}
            </h3>
            {sha && <code className="font-mono text-[12.5px] text-fg select-all">{sha}</code>}
            {message && (
                <p
                    className="line-clamp-2 text-[12.5px] leading-[18px] [overflow-wrap:anywhere] text-fg-2"
                    title={message}
                >
                    {message}
                </p>
            )}
            {note && <p className="mt-auto text-meta text-fg-muted">{note}</p>}
        </section>
    );
}

function Fact({ icon, children }: { icon: 'restart' | 'database'; children: ReactNode }) {
    return (
        <li className="flex items-start gap-2">
            <Icon name={icon} size={14} className="mt-0.5 shrink-0 text-fg-muted" />
            <span className="min-w-0">{children}</span>
        </li>
    );
}

/** Beside each other it points right, on a phone down. */
function Arrow() {
    return (
        <span aria-hidden="true" className="grid h-9 place-items-center text-fg-muted sm:h-auto">
            <svg viewBox="0 0 24 24" width="20" height="20" focusable="false" className="rotate-90 sm:rotate-0">
                <path
                    d="M4 12h15m-6-6 6 6-6 6"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="1.8"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                />
            </svg>
        </span>
    );
}
