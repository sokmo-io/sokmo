import { useEffect, useId, useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { ChevronRight, Shield } from '@/components/icons';
import { Switch } from '@/components/Switch';
import type { ProtectionSave } from '@/hooks/useProtection';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatList, formatNumber } from '@/lib/format';
import { sayLimit } from '@/lib/protection';
import { sayUploads } from '@/lib/uploads';
import type { ProtectionLimit, SiteDetail, SiteProtection, VisitorLimit } from '@/types/models';

import { LimitBar, LimitStepper } from './Limits';
import { UploadsDialog } from './Uploads';

/** Beside the numbers they share the height of the column. */
const row = 'flex flex-col justify-center px-4 py-[13px] xl:grow';
const about = 'text-[12px] leading-4 text-pretty text-fg-muted';
const quiet = 'tap-compact text-fg-2 underline decoration-line-strong underline-offset-2 hover:text-fg';

const limits: Record<ProtectionLimit, { name: string; unit: string; spoken: string }> = {
    sign_in: { name: 'Sign-in', unit: 'tries in a minute', spoken: 'Sign-in tries in a minute' },
    site: { name: 'Whole site', unit: 'requests in a minute', spoken: 'Requests in a minute, whole site' },
};

/** What the scanner check looks for in this app. */
function scannerWords({ on, has, unread }: SiteProtection['scanners']): string {
    if (!on) return 'Nobody is stopped for the page they ask for.';
    if (unread)
        return 'Sokmo has not read the code of your app yet. Until then it refuses only secret files such as /.env.';
    if (has.length === 0) return 'Such as /wp-login.php or /.env. Your app has none of them.';
    const own = has.map((check) => (check === 'wordpress' ? 'WordPress pages' : 'pages of a database tool'));
    return `Such as ${has.includes('wordpress') ? '/phpmyadmin' : '/wp-login.php'} or /.env. Your app has ${formatList(own)} itself, so those stay open.`;
}

const WAITS: Record<NonNullable<SiteProtection['limits']['needs']>, string> = {
    real_address: 'Waits until Sokmo sees the real address.',
    nginx: 'This limit needs Nginx, and this server has Caddy.',
};

/** What Protection checks: three switches, and how much one visitor may do. */
export function Checks({
    site,
    protection,
    save,
    canManage,
    className,
}: {
    site: SiteDetail;
    protection: SiteProtection;
    save: ProtectionSave;
    canManage: boolean;
    className?: string;
}) {
    const { scanners } = protection;
    const change = save.pending?.change;
    const waits = protection.limits.needs;
    const limiting = change?.limits ?? protection.limits.on;
    const roomy = useRoomy();
    const [draft, setDraft] = useState<Partial<Record<ProtectionLimit, number>>>({});
    const [sheet, setSheet] = useState<ProtectionLimit>();
    const [path, setPath] = useState(false);
    const [files, setFiles] = useState(false);
    const uploads = {
        ...protection.uploads,
        on: change?.uploads?.on ?? protection.uploads.on,
    };
    // Each number follows only its own limit: one that is saved elsewhere leaves a draft of the other alone.
    useEffect(() => setDraft((now) => ({ ...now, sign_in: undefined })), [protection.limits.sign_in.per_minute]);
    useEffect(() => setDraft((now) => ({ ...now, site: undefined })), [protection.limits.site.per_minute]);
    const changed = (Object.keys(draft) as ProtectionLimit[]).filter(
        (check) => draft[check] !== undefined && draft[check] !== protection.limits[check].per_minute,
    );
    const keep = (checks: ProtectionLimit[], done?: () => void) =>
        save.put('checks', Object.fromEntries(checks.map((check) => [check, { per_minute: draft[check] }])), done);
    const limitRow = (check: ProtectionLimit) => ({
        check,
        limit: protection.limits[check],
        value: draft[check] ?? protection.limits[check].per_minute,
        locked: !canManage || save.busy,
        onChange: (value: number) => setDraft((now) => ({ ...now, [check]: value })),
        onTurnOn: () => save.put('checks', { [check]: { on: true } }),
        canManage,
    });
    const signIn = protection.limits.sign_in;
    const where = (
        <>
            tries in a minute at{' '}
            {canManage && roomy ? (
                <button type="button" aria-haspopup="dialog" onClick={() => setPath(true)} className={quiet}>
                    <span className="sr-only">Change the page: </span>
                    <span className="font-mono text-[11.5px] [overflow-wrap:anywhere]">{signIn.path}</span>
                </button>
            ) : (
                <span className="font-mono text-[11.5px] [overflow-wrap:anywhere]">{signIn.path}</span>
            )}
        </>
    );
    const signInNote = [
        protection.mode === 'on' && signIn.only_watches && 'It only counts until you answer the question.',
        signIn.unseen === 'livewire' &&
            'Forms made with Livewire can go to another path. This limit does not see those.',
    ].filter(Boolean);
    return (
        <>
            <Card
                as="section"
                aria-labelledby="protection-checks"
                className={cn('flex flex-col overflow-hidden', className)}
            >
                <CardHeader id="protection-checks" title="What it checks" icon={Shield} />
                <div className="flex flex-1 flex-col divide-y divide-line-muted border-t border-line-muted">
                    <SwitchRow
                        name="Pages that only scanners ask for"
                        on={change?.scanners ?? scanners.on}
                        canManage={canManage}
                        disabled={save.busy && change?.scanners === undefined}
                        onChange={(on) => !save.busy && save.put('scanners', { scanners: on })}
                        refused={save.refusedAt('scanners')}
                    >
                        {scannerWords({ ...scanners, on: change?.scanners ?? scanners.on })}
                    </SwitchRow>
                    <SwitchRow
                        name="Too many requests from one visitor"
                        on={!waits && limiting}
                        canManage={canManage}
                        disabled={waits !== null || (save.busy && change?.limits === undefined)}
                        onChange={(on) => !save.busy && save.put('limits', { limits: on })}
                        refused={save.refusedAt('limits')}
                    >
                        {waits ? WAITS[waits] : !limiting && 'One visitor may send as many as they like.'}
                    </SwitchRow>
                    {!waits && limiting && (
                        <>
                            <LimitRow
                                {...limitRow('sign_in')}
                                unit={where}
                                note={signInNote.join(' ')}
                                onOpen={() => setSheet('sign_in')}
                            />
                            <LimitRow {...limitRow('site')} onOpen={() => setSheet('site')} />
                        </>
                    )}
                    {roomy && changed.length > 0 && (
                        <div className="flex items-center justify-end gap-2 px-4 py-3 motion-safe:animate-fade-in">
                            <Button size="sm" variant="invisible" disabled={save.busy} onClick={() => setDraft({})}>
                                Undo
                            </Button>
                            <Button
                                size="sm"
                                variant="default"
                                loading={save.pending?.place === 'checks'}
                                loadingText="Saving"
                                onClick={() => keep(changed)}
                            >
                                {changed.length > 1 ? 'Save the limits' : 'Save the limit'}
                            </Button>
                        </div>
                    )}
                    {!sheet && !path && save.refusedAt('checks').length > 0 && (
                        <div className="px-4 py-3">
                            <FormAlert messages={save.refusedAt('checks')} />
                        </div>
                    )}
                    <SwitchRow
                        name="Uploaded files"
                        on={uploads.on}
                        canManage={canManage}
                        disabled={save.busy && change?.uploads?.on === undefined}
                        onChange={(on) => !save.busy && save.put('uploads', { uploads: { on } })}
                        refused={save.refusedAt('uploads')}
                        below={
                            canManage &&
                            uploads.on && (
                                <Button
                                    size="sm"
                                    variant="default"
                                    aria-haspopup="dialog"
                                    disabled={save.busy}
                                    onClick={() => setFiles(true)}
                                >
                                    Choose what it does
                                </Button>
                            )
                        }
                    >
                        {sayUploads({ ...protection, uploads })}
                    </SwitchRow>
                    <p className="mt-auto px-4 pt-[11px] pb-[13px] text-[12px] leading-[17px] text-pretty text-fg-muted">
                        {canManage
                            ? 'It does not repair a weakness in your app. Keep your packages up to date.'
                            : 'Only an owner or admin can change this.'}
                    </p>
                </div>
            </Card>
            <LimitSheet
                {...limitRow(sheet ?? 'site')}
                check={sheet}
                save={save}
                onSave={(check) => keep([check], () => setSheet(undefined))}
                onClose={() => {
                    setSheet(undefined);
                    setDraft({});
                    save.forget();
                }}
                onPath={
                    sheet === 'sign_in' && canManage
                        ? () => {
                              setSheet(undefined);
                              setDraft({});
                              setPath(true);
                          }
                        : undefined
                }
                path={signIn.path}
            />
            <UploadsDialog
                open={files}
                site={site}
                protection={protection}
                save={save}
                onClose={() => {
                    setFiles(false);
                    save.forget();
                }}
            />
            <PathDialog
                open={path}
                path={signIn.path}
                save={save}
                onClose={() => {
                    setPath(false);
                    save.forget();
                }}
            />
        </>
    );
}

function SwitchRow({
    name,
    on,
    canManage,
    disabled,
    onChange,
    refused,
    below,
    children,
}: {
    name: string;
    on: boolean;
    canManage: boolean;
    disabled: boolean;
    onChange: (on: boolean) => void;
    refused: string[];
    /** A button for more. */
    below?: ReactNode;
    children?: ReactNode;
}) {
    const id = useId();
    return (
        <div className={row}>
            <div className="flex items-start gap-3.5">
                <div className="min-w-0 flex-1">
                    <label htmlFor={canManage ? id : undefined} className="block text-[13px] leading-5 font-medium">
                        {name}
                    </label>
                    {children && (
                        <p id={`${id}-about`} className={about}>
                            {children}
                        </p>
                    )}
                </div>
                {canManage ? (
                    <Switch
                        id={id}
                        checked={on}
                        disabled={disabled}
                        aria-describedby={children ? `${id}-about` : undefined}
                        onCheckedChange={onChange}
                    />
                ) : (
                    <span className="text-[13px] leading-5 text-fg-2">{on ? 'On' : 'Off'}</span>
                )}
            </div>
            {below && <div className="mt-2.5 flex">{below}</div>}
            <FormAlert className="mt-2.5" messages={refused} />
        </div>
    );
}

interface LimitRowProps {
    check: ProtectionLimit;
    limit: VisitorLimit;
    /** What is chosen, also before it is saved. */
    value: number;
    locked: boolean;
    canManage: boolean;
    onChange: (value: number) => void;
    onTurnOn: () => void;
}

function LimitRow({
    check,
    limit,
    value,
    locked,
    canManage,
    onChange,
    onTurnOn,
    onOpen,
    unit = limits[check].unit,
    note,
}: LimitRowProps & { onOpen: () => void; unit?: ReactNode; note?: string }) {
    const roomy = useRoomy();
    const { name, spoken } = limits[check];
    const words = (
        <span className="min-w-0 flex-1">
            <span className="block text-[13px] leading-5 font-medium">{name}</span>
            <span className={cn('block', about)}>{limit.on ? unit : 'This limit is off.'}</span>
        </span>
    );
    const below = limit.on && (
        <>
            <LimitBarOf steps={limit.steps} value={value} />
            <span className={cn('block', about)}>
                {sayLimit(value)}.{note && ` ${note}`}
            </span>
        </>
    );
    if (!roomy && limit.on)
        return (
            <button
                type="button"
                aria-haspopup="dialog"
                onClick={onOpen}
                className={cn(row, 'focus-inset text-left active:bg-hover')}
            >
                <span className="flex w-full items-center gap-3">
                    {words}
                    <span className="nums text-[14px] font-medium">{formatNumber(value)}</span>
                    <ChevronRight size={16} aria-hidden="true" className="-mr-1 shrink-0 text-fg-muted" />
                </span>
                {below}
            </button>
        );
    return (
        <div className={row}>
            <div className="flex items-center gap-3.5">
                {words}
                {!limit.on ? (
                    canManage && (
                        <Button size="sm" variant="default" disabled={locked} onClick={onTurnOn}>
                            Turn on<span className="sr-only"> the limit: {spoken}</span>
                        </Button>
                    )
                ) : canManage ? (
                    <LimitStepper
                        label={spoken}
                        value={value}
                        steps={limit.steps}
                        disabled={locked}
                        onChange={onChange}
                    />
                ) : (
                    <span className="nums text-[14px] font-medium">{formatNumber(value)}</span>
                )}
            </div>
            {below}
        </div>
    );
}

const LimitBarOf = (props: { steps: number[]; value: number }) => <LimitBar {...props} className="mt-[5px] mb-[3px]" />;

/** A limit on a phone, with room for the thumb. */
function LimitSheet({
    check,
    limit,
    value,
    locked,
    canManage,
    onChange,
    save,
    onSave,
    onClose,
    onPath,
    path,
}: Omit<LimitRowProps, 'check' | 'onTurnOn'> & {
    check?: ProtectionLimit;
    save: ProtectionSave;
    onSave: (check: ProtectionLimit) => void;
    onClose: () => void;
    onPath?: () => void;
    path: string;
}) {
    return (
        <Dialog
            open={check !== undefined}
            onClose={onClose}
            locked={save.busy}
            title={check === 'sign_in' ? 'Sign-in limit' : 'Limit of the whole site'}
            description={
                check === 'sign_in'
                    ? 'Tries that one visitor may make in a minute.'
                    : 'Requests that one visitor may send in a minute.'
            }
            closeButton={!canManage}
        >
            {check && (
                <div className="flex flex-col gap-4 text-[12.5px] leading-[18px]">
                    {canManage ? (
                        <LimitStepper
                            large
                            first
                            label={limits[check].spoken}
                            value={value}
                            steps={limit.steps}
                            disabled={locked}
                            onChange={onChange}
                        />
                    ) : (
                        <p className="nums text-[20px] font-medium">{formatNumber(value)}</p>
                    )}
                    <div>
                        <LimitBar steps={limit.steps} value={value} className="mb-1" />
                        <p className="text-fg-2">{sayLimit(value)}.</p>
                    </div>
                    {onPath && (
                        <p className="text-fg-muted">
                            It counts at{' '}
                            <button type="button" onClick={onPath} className={cn(quiet, 'font-mono')}>
                                <span className="sr-only">Change the page: </span>
                                {path}
                            </button>
                        </p>
                    )}
                    <FormAlert messages={save.refusedAt('checks')} />
                    {canManage && (
                        <ActionBar cancel={onClose} busy={save.busy}>
                            <Button
                                disabled={value === limit.per_minute}
                                loading={save.busy}
                                loadingText="Saving"
                                onClick={() => onSave(check)}
                            >
                                Save
                            </Button>
                        </ActionBar>
                    )}
                </div>
            )}
        </Dialog>
    );
}

/** The page where people sign in, for apps that have it somewhere else. */
function PathDialog({
    open,
    path,
    save,
    onClose,
}: {
    open: boolean;
    path: string;
    save: ProtectionSave;
    onClose: () => void;
}) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            locked={save.busy}
            title="Where people sign in"
            description="The sign-in limit counts the tries that are sent to this page."
        >
            <PathForm path={path} save={save} onClose={onClose} />
        </Dialog>
    );
}

function PathForm({ path, save, onClose }: { path: string; save: ProtectionSave; onClose: () => void }) {
    const [value, setValue] = useState(path);
    const next = value.trim();
    return (
        <form
            noValidate
            className="flex flex-col gap-4"
            onSubmit={(event) => {
                event.preventDefault();
                if (next && next !== path) save.put('checks', { sign_in: { path: next } }, onClose);
            }}
        >
            <Field label="Page" error={save.refusedAt('checks')[0]}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        mono
                        data-autofocus
                        value={value}
                        placeholder="/login"
                        autoComplete="off"
                        autoCapitalize="none"
                        autoCorrect="off"
                        spellCheck={false}
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        disabled={save.busy}
                        onChange={(event) => setValue(event.target.value)}
                    />
                )}
            </Field>
            <ActionBar cancel={onClose} busy={save.busy}>
                <Button type="submit" disabled={!next || next === path} loading={save.busy} loadingText="Saving">
                    Save
                </Button>
            </ActionBar>
        </form>
    );
}
