import { router } from '@inertiajs/react';
import { useEffect, useRef, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { PartMark, partName } from '@/components/icons/Chips';
import { Key, X, Check } from '@/components/icons';
import { SiteMark } from '@/components/SiteMark';
import { Spinner } from '@/components/Spinner';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { notify } from '@/components/Toast';
import { cn } from '@/lib/cn';
import type { SiteDetail } from '@/types/models';
import type { PasswordChange } from '@/types/pages';

type Site = Pick<SiteDetail, 'id' | 'name' | 'runtime' | 'favicon_url' | 'database_kind'>;

/** Whether Sokmo is still at it. While an old password waits for its server, too. */
export function passwordMoves(change?: PasswordChange | null) {
    return change?.state === 'queued' || change?.state === 'running' || change?.state === 'undoing';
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
            {canManage && !moving && (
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
            return change.waiting ? (
                <Line mark={<StatusMark tone="bad" size={9} />} title="The old password is not back yet">
                    {change.error} The app may be without its database. Sokmo tries again by itself.
                </Line>
            ) : (
                <Line mark={<Spinner size={14} />} title="The old password goes back…">
                    {change.error}
                </Line>
            );
        case 'kept':
            return (
                <Line mark={<StatusMark tone="warn" size={9} />} title="The app kept its old password">
                    {change.error}
                </Line>
            );
        case 'done':
            return (
                <Line
                    mark={<StatusMark tone="ok" size={9} />}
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
        <Dialog
            open={open}
            onClose={onClose}
            locked={busy}
            title="Give the app a new database password?"
            className="w-[min(520px,calc(100vw-2rem))]"
        >
            <Picture site={site} />
            <ol className="grid gap-2 text-[12.5px] leading-[18px] text-fg-2">
                <Step number={1}>
                    The old password stops. {partName(site.database_kind ?? 'postgresql')} takes only the new one.
                </Step>
                <Step number={2}>The new one goes to the app, in its environment.</Step>
                <Step number={3}>
                    The app restarts, with its workers and scheduler. A page may fail in that second.
                </Step>
            </ol>
            <div className="flex flex-col gap-1.5 border-t border-line-muted pt-3.5 text-[12.5px] leading-[18px] text-fg-2">
                <p>
                    <b className="font-medium text-fg">Did somebody copy the old password?</b> They need the new one,
                    from “Show password” on this page.
                </p>
                <p>When the app does not answer with the new password, the old one comes back by itself.</p>
            </div>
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

function Step({ number, children }: { number: number; children: ReactNode }) {
    return (
        <li className="grid grid-cols-[20px_minmax(0,1fr)] gap-x-2.5">
            <span
                aria-hidden="true"
                className="num grid size-5 place-items-center rounded-full bg-raised text-[11px] font-semibold text-fg"
            >
                {number}
            </span>
            <span className="pt-px">{children}</span>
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
    const Mark = works ? Check : X;
    const line = cn(
        'h-0 min-w-2 flex-1 border-t-2',
        works ? 'border-success-line' : 'border-dashed border-danger-line',
    );
    return (
        <div className="flex items-center">
            <i className={line} />
            <span
                className={cn(
                    'flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-[12px] font-medium',
                    works
                        ? 'border-success-line bg-success-muted text-success-fg'
                        : 'border-danger-line bg-danger-muted text-danger-fg',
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
