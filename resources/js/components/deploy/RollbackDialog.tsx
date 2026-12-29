import { Commit } from '@/components/Commit';
import { useEffect, useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Icon } from '@/components/Icon';
import { StatusPill } from '@/components/Badge';
import { ArrowRight } from '@/components/icons';
import { Skeleton } from '@/components/Skeleton';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { goesAndStays } from '@/lib/deployChanges';
import { panelJson } from '@/lib/panelHttp';
import type { DeploymentRow, GoingBack, SiteDetail } from '@/types/models';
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
            size="lg"
        >
            {target && (
                <div className="grid gap-4 text-ui">
                    <div className="grid sm:grid-cols-[minmax(0,1fr)_2.75rem_minmax(0,1fr)]">
                        <ReleaseBox
                            title="Serving now"
                            sha={
                                site.release_sha && (
                                    <>
                                        <Commit repo={site.repository} sha={site.release_sha} />
                                        {number(target.live_id)}
                                    </>
                                )
                            }
                            message={live?.message}
                            note={live?.live_at && <Time at={live.live_at} prefix="live since " />}
                        />
                        <Arrow />
                        <ReleaseBox
                            title="Comes back"
                            next
                            sha={
                                <>
                                    <Commit repo={site.repository} sha={target.sha} />
                                    {number(target.release_id)}
                                </>
                            }
                            message={target.message}
                            note={target.built_with && `built with ${target.built_with}`}
                        />
                    </div>
                    <Difference key={target.release_id} siteId={site.id} />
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
    sha: ReactNode;
    message?: string;
    note?: ReactNode;
    /** The one that will serve. */
    next?: boolean;
}) {
    return (
        <section
            className={cn(
                'flex min-w-0 flex-col gap-1.5 rounded-lg border p-3',
                next ? 'border-success-line bg-success-muted' : 'border-dashed border-line-strong',
            )}
        >
            <h3 className="flex min-h-5 items-center gap-2 text-[12.5px] leading-4 font-semibold text-fg">
                <Icon name="release" size={16} className="shrink-0 text-fg-2" />
                {title}
                {next && (
                    <span className="ml-auto inline-flex font-normal">
                        <StatusPill tone="ok">Next</StatusPill>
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

/** What goes away and what stays. The dialog asks when it opens, and works without the answer. */
function Difference({ siteId }: { siteId: string }) {
    const [back, setBack] = useState<GoingBack | null>(null);
    const [asking, setAsking] = useState(true);
    useEffect(() => {
        const controller = new AbortController();
        panelJson<GoingBack | null>({
            method: 'get',
            url: `/sites/${siteId}/rollback`,
            signal: controller.signal,
        })
            .then(setBack, () => {})
            .finally(() => controller.signal.aborted || setAsking(false));
        return () => controller.abort();
    }, [siteId]);
    const facts = back && goesAndStays(back);
    return (
        <div className="overflow-hidden rounded-lg border border-line bg-raised text-[12.5px] leading-[18px] text-fg-2">
            <div className="grid divide-line max-sm:divide-y sm:min-h-[104px] sm:grid-cols-2 sm:divide-x">
                <Part title="Goes away" asking={asking}>
                    <li>{facts?.goes ?? 'The code of the release that is live'}</li>
                    {facts?.titles.map((title, index) => (
                        <li key={index} title={title} className="line-clamp-1 [overflow-wrap:anywhere] text-fg-muted">
                            {title}
                        </li>
                    ))}
                </Part>
                <Part title="Stays as it is" asking={asking}>
                    {facts?.stays.map((what) => (
                        <li key={what} title={what} className="line-clamp-3 [overflow-wrap:anywhere]">
                            {what}
                        </li>
                    ))}
                    <li>
                        {facts?.stays.length
                            ? 'All data in the database'
                            : 'The database with its migrations and data, and the environment'}
                    </li>
                </Part>
            </div>
            <p className="flex items-center gap-2 border-t border-line px-3 py-2">
                <Icon name="restart" size={14} className="shrink-0 text-fg-muted" />
                The app and its workers restart.
            </p>
        </div>
    );
}

function Part({ title, asking, children }: { title: string; asking: boolean; children: ReactNode }) {
    return (
        <section className="min-w-0 px-3 py-2.5">
            <h3 className="font-semibold text-fg">{title}</h3>
            {asking ? (
                <div role="status" aria-label="Reading what changed" className="mt-1.5 grid gap-2">
                    <Skeleton className="w-4/5" />
                    <Skeleton className="w-3/5" />
                </div>
            ) : (
                <ul className="mt-1 grid gap-0.5">{children}</ul>
            )}
        </section>
    );
}

/** Beside each other it points right, on a phone down. */
function Arrow() {
    return (
        <span aria-hidden="true" className="grid h-9 place-items-center text-fg-muted sm:h-auto">
            <ArrowRight size={20} className="rotate-90 sm:rotate-0" />
        </span>
    );
}
