import { tile } from '@/components/Tile';
import { router } from '@inertiajs/react';
import { useEffect, useRef, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { Icon, type IconSource } from '@/components/Icon';
import { PartMark, partName } from '@/components/icons/Chips';
import { Key, Minus, Check, Rollback } from '@/components/icons';
import { SiteMark } from '@/components/SiteMark';
import { Spinner } from '@/components/Spinner';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { notify, visitToast } from '@/components/Toast';
import { cn } from '@/lib/cn';
import type { SiteDetail } from '@/types/models';
import type { PasswordChange } from '@/types/pages';

type Site = Pick<SiteDetail, 'id' | 'name' | 'runtime' | 'favicon_url' | 'database_kind'>;

/** Whether Sokmo is still at it. While an old password waits for its server, too. */
export function passwordMoves(change?: PasswordChange | null) {
    return change?.state === 'queued' || change?.state === 'running' || change?.state === 'undoing';
}

function retry(site: Site, change: PasswordChange) {
    router.post(
        `/sites/${site.id}/database/password/${change.id}/retry`,
        {},
        {
            preserveScroll: true,
            ...visitToast({ loading: 'Requesting another attempt…', failed: 'Couldn’t start. Try again.' }),
        },
    );
}

/** The foot of the app's login: how its last new password went, and the button for another one. */
export function NewPassword({
    site,
    change,
    canManage,
}: {
    site: Site;
    change?: PasswordChange | null;
    canManage: boolean;
}) {
    const [open, setOpen] = useState(false);
    const moving = passwordMoves(change);
    const watched = useRef(moving ? change?.id : undefined);
    useEffect(() => {
        if (moving) watched.current = change?.id;
        else if (change && watched.current === change.id) {
            watched.current = undefined;
            if (change.state === 'done') notify('success', `The database of ${site.name} has a new password.`);
        }
    }, [change?.id, change?.state]);

    if (!canManage && !change) return null;
    const kept = change?.state === 'kept';
    return (
        <div className="flex flex-wrap items-center gap-x-4 gap-y-3 border-t border-line-muted px-4 py-3">
            <div
                role={change ? 'status' : undefined}
                className="min-w-0 flex-[1_1_16rem] text-[12.5px] leading-[18px] text-fg-2"
            >
                <News change={change} />
            </div>
            {canManage && change?.state === 'undoing' && change.waiting && change.repair && (
                <Button variant="default" className="max-sm:ml-auto" icon="refresh" onClick={() => retry(site, change)}>
                    Try again
                </Button>
            )}
            {canManage && !moving && !(change?.state === 'unknown' && change.unfinished) && (
                <Button variant="default" className="max-sm:ml-auto" icon={Key} onClick={() => setOpen(true)}>
                    {kept ? 'Try again' : 'New password'}
                </Button>
            )}
            <Ask site={site} open={open} onClose={() => setOpen(false)} />
        </div>
    );
}

function News({ change }: { change?: PasswordChange | null }) {
    switch (change?.state) {
        case 'queued':
        case 'running':
            return (
                <Line mark={<Spinner size={14} />} title="The app is getting a new password…">
                    It restarts for a moment. Deploys and other changes of this site wait.
                </Line>
            );
        case 'undoing':
            if (change.retry_queued) {
                return (
                    <Line mark={<Spinner size={14} />} title="Waiting for the site to be free">
                        The app may be without its database. Sokmo will try again when the site is free.
                    </Line>
                );
            }
            if (change.waiting && change.repair) {
                return (
                    <Line mark={<StatusMark tone="bad" />} title="The old password is not back yet">
                        {change.error} Sokmo also tries again by itself every 30 minutes.
                    </Line>
                );
            }
            return change.waiting ? (
                <Line mark={<StatusMark tone="bad" />} title="The old password is not back yet">
                    {change.error} The app may be without its database. Sokmo tries again by itself.
                </Line>
            ) : (
                <Line mark={<Spinner size={14} />} title="The old password goes back…">
                    {change.error}
                </Line>
            );
        case 'unknown':
            return (
                <Line mark={<StatusMark tone="neutral" />} title="Unknown">
                    Update Sokmo to see how the password change went.
                </Line>
            );
        case 'kept':
            return (
                <Line mark={<StatusMark tone="warn" />} title="The password change did not finish">
                    {change.error}
                </Line>
            );
        case 'done':
            return (
                <Line
                    mark={<StatusMark tone="ok" />}
                    title={
                        <>
                            The password is new since <Time at={change.at} mode="near" />
                        </>
                    }
                >
                    The app has it. Copies of the old one no longer work.
                </Line>
            );
        default:
            return <>Did somebody see the password? Make a new one. Sokmo gives it to the app and restarts it.</>;
    }
}

function Line({ mark, title, children }: { mark: ReactNode; title: ReactNode; children?: ReactNode }) {
    return (
        <div className="grid grid-cols-[14px_minmax(0,1fr)] gap-x-2.5">
            <span className="grid h-[18px] place-items-center">{mark}</span>
            <p className="font-medium text-fg">{title}</p>
            {children && <p className="col-start-2 [overflow-wrap:anywhere]">{children}</p>}
        </div>
    );
}

function Ask({ site, open, onClose }: { site: Site; open: boolean; onClose: () => void }) {
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    useEffect(() => {
        if (open) setError(null);
    }, [open]);

    function start() {
        setError(null);
        router.post(
            `/sites/${site.id}/database/password`,
            {},
            {
                preserveScroll: true,
                preserveState: true,
                onStart: () => setBusy(true),
                onSuccess: onClose,
                onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t start. Please try again.'),
                onFinish: () => setBusy(false),
            },
        );
    }

    return (
        <Dialog open={open} onClose={onClose} locked={busy} title="Give the app a new database password?" size="lg">
            <Picture site={site} />
            <ul className="grid gap-3 text-[12.5px] leading-[18px] text-fg-muted">
                <Point icon={Minus} title="The old password stops">
                    Whoever copied it needs the new one, from “Show password” on this page.
                </Point>
                <Point icon="refresh" title="The app restarts with the new one">
                    Its workers and scheduler too. A page may fail in that second.
                </Point>
                <Point icon={Rollback} title="It goes back by itself">
                    When the app does not answer with the new password, the old one comes back.
                </Point>
            </ul>
            <FormAlert messages={[error]} />
            <div className="flex flex-wrap justify-end gap-2">
                <Button variant="default" onClick={onClose} disabled={busy}>
                    Cancel
                </Button>
                <Button variant="primary" loading={busy} onClick={start} data-autofocus>
                    New password
                </Button>
            </div>
        </Dialog>
    );
}

function Point({ icon, title, children }: { icon: IconSource; title: string; children: ReactNode }) {
    return (
        <li className="grid grid-cols-[28px_minmax(0,1fr)] gap-x-3">
            <span aria-hidden="true" className={cn(tile.sm, 'border border-line bg-raised text-fg-2')}>
                <Icon name={icon} size={16} />
            </span>
            <div>
                <p className="font-medium text-fg">{title}</p>
                <p className="text-pretty">{children}</p>
            </div>
        </li>
    );
}

/** The app and its database, with the old way cut and the new one open. */
function Picture({ site }: { site: Site }) {
    return (
        <div
            role="img"
            aria-label={`${site.name} loses its old password and reaches ${partName(site.database_kind ?? 'postgresql')} with a new one`}
            className="grid grid-cols-[72px_minmax(0,1fr)_72px] items-center rounded-lg border border-line bg-sunken px-3 py-4 sm:grid-cols-[88px_minmax(0,1fr)_88px] sm:px-4"
        >
            <Place mark={<SiteMark site={site} size={24} />} name="App" />
            <div className="flex min-w-0 flex-col gap-3">
                <Way label="Old" />
                <Way label="New" works />
            </div>
            <Place mark={<PartMark part={site.database_kind ?? 'postgresql'} size={24} />} name="Database" />
        </div>
    );
}

function Place({ mark, name }: { mark: ReactNode; name: string }) {
    return (
        <div className="flex h-[76px] flex-col items-center justify-center gap-2 rounded-lg border border-line-strong bg-subtle text-[12px] leading-4 font-medium text-fg">
            <span className="grid size-6 place-items-center">{mark}</span>
            {name}
        </div>
    );
}

function Way({ label, works = false }: { label: string; works?: boolean }) {
    const Mark = works ? Check : Minus;
    const line = cn(
        'h-0 min-w-2 flex-1 border-t-2',
        works ? 'border-success-line' : 'border-dashed border-line-strong',
    );
    return (
        <div className="flex items-center">
            <i className={line} />
            <span
                className={cn(
                    'flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-[12px] font-medium',
                    works
                        ? 'border-success-line bg-success-muted text-success-fg'
                        : 'border-line-strong bg-raised text-fg-muted',
                )}
            >
                <Key size={14} />
                {label}
                <Mark size={12} />
            </span>
            <i className={line} />
        </div>
    );
}
