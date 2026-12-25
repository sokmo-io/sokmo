import { useId, useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Checkbox } from '@/components/Checkbox';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { Alert, Check, Key, Rollback, Shield } from '@/components/icons';
import type { ProtectionSave } from '@/hooks/useProtection';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { sayLimit, stepFor, wordOf } from '@/lib/protection';
import { isLivewire } from '@/lib/uploads';
import type { ProtectionAllow, ProtectionLimit, ProtectionSeen, SiteDetail, SiteProtection } from '@/types/models';

import { SmallWay } from './Flow';
import { LimitStepper } from './Limits';

/** The most that one request can allow. */
const AT_ONCE = 20;

function Fact({ mark, children }: { mark: ReactNode; children: ReactNode }) {
    return (
        <li className="grid grid-cols-[16px_minmax(0,1fr)] gap-2.5 text-[12.5px] leading-[18px] text-pretty text-fg-2">
            <span className="grid h-[18px] place-items-center text-fg-muted">{mark}</span>
            <span>{children}</span>
        </li>
    );
}

export interface AskedAllow {
    allow: ProtectionAllow;
    /** What was counted, as a sentence. */
    counted?: string;
    /** All addresses, when the server names only some of them. */
    addressCount?: number;
    /** A page that stays refused, whatever is allowed. */
    still?: string;
}

interface Words {
    title: ReactNode;
    now: string;
    after: string;
    only: string;
    risk: string;
    /** What stays refused there. */
    never?: string;
}

function words(allow: ProtectionAllow, protection: SiteProtection, chosen: string[]): Words {
    const { sign_in, site } = protection.limits;
    const refused = protection.mode === 'on' ? 'Refused' : 'Would be refused';
    if (allow.what === 'pages') {
        const wordpress = allow.check === 'wordpress';
        return {
            title: wordpress ? 'Allow WordPress pages?' : 'Allow the pages of database tools?',
            now: `${refused} for everybody.`,
            after: 'Your app answers them itself.',
            only: `Only ${wordpress ? 'these pages' : 'these tools'}. The other scanner pages stay refused.`,
            risk: wordpress
                ? 'Scanners reach your app with them too.'
                : 'Scanners reach the tool too. Use a strong password for it.',
        };
    }
    if (allow.what === 'path' && allow.check === 'uploads')
        return {
            title: (
                <>
                    Allow scripts at <Name>{allow.path}</Name>?
                </>
            ),
            now: `${refused}, before your app gets them.`,
            after: 'Your app gets them too.',
            only: isLivewire(allow.path)
                ? 'All forms made with Livewire, because they send their files to this one page.'
                : 'Only this page. The others go on refusing scripts.',
            risk: 'Everybody who can use this page can send scripts to your app.',
            never: 'Files that change how a server works stay refused.',
        };
    if (allow.what === 'path')
        return {
            title: (
                <>
                    Allow any number of requests to <Name>{allow.path}</Name>?
                </>
            ),
            now: `${refused} after ${formatNumber(site.per_minute)} requests in a minute.`,
            after: 'As many requests as anybody sends.',
            only: 'Only this page. The rest of the site keeps the limit.',
            risk: 'If somebody sends far too many requests to it, this limit no longer slows them down.',
        };
    const signIn = allow.check === 'sign_in';
    const one = allow.addresses.length === 1;
    return {
        title: (
            <>
                Allow {signIn ? 'sign-in tries' : 'any number of requests'} from{' '}
                {one ? <Name>{allow.addresses[0]}</Name> : plural(chosen.length, 'address', 'addresses')}?
            </>
        ),
        now: `${refused} after ${formatNumber(signIn ? sign_in.per_minute : site.per_minute)} ${signIn ? 'tries' : 'requests'} in a minute.`,
        after: `As many ${signIn ? 'tries' : 'requests'} as they need.`,
        only: `Only ${one ? 'this address' : 'these addresses'}. Everybody else keeps the limit.`,
        risk: signIn
            ? 'If somebody there guesses passwords, this limit no longer slows them down.'
            : 'If somebody there sends far too many requests, this limit no longer slows them down.',
    };
}

const Name = ({ children }: { children: ReactNode }) => (
    <span className="font-mono text-[0.96em] [overflow-wrap:anywhere]">{children}</span>
);

/** Says what somebody gives up before they allow it. */
export function AllowDialog({
    site,
    protection,
    asked,
    save,
    onClose,
}: {
    site: SiteDetail;
    protection: SiteProtection;
    asked?: AskedAllow;
    save: ProtectionSave;
    onClose: () => void;
}) {
    // The title counts what is chosen below it.
    const [left, setLeft] = useState<{ of: AskedAllow; out: string[] }>();
    const out = asked && left?.of === asked ? left.out : [];
    const allow = asked?.allow;
    const every = allow?.what === 'address' ? allow.addresses.slice(0, AT_ONCE) : [];
    const chosen = every.filter((address) => !out.includes(address));
    const say = allow && words(allow, protection, chosen);
    const more = (asked?.addressCount ?? every.length) - every.length;
    const close = () => {
        save.forget();
        onClose();
    };
    return (
        <Dialog
            open={asked !== undefined}
            onClose={close}
            locked={save.busy}
            title={say?.title}
            description={asked?.counted}
            className="w-[min(480px,calc(100vw-2rem))]"
        >
            {asked && allow && say && (
                <div className="flex flex-col gap-4">
                    {every.length > 1 && (
                        <fieldset disabled={save.busy} className="min-w-0">
                            <legend className="sr-only">Addresses to allow</legend>
                            <div className="flex max-h-56 flex-col overflow-y-auto overscroll-contain rounded-[10px] border border-line">
                                {every.map((address) => (
                                    <label
                                        key={address}
                                        className="flex min-h-9 shrink-0 cursor-pointer items-center gap-2.5 border-t border-line-muted px-3 first:border-t-0 pointer-coarse:min-h-11"
                                    >
                                        <Checkbox
                                            checked={!out.includes(address)}
                                            onCheckedChange={(on) =>
                                                setLeft({
                                                    of: asked,
                                                    out: on ? out.filter((one) => one !== address) : [...out, address],
                                                })
                                            }
                                        />
                                        <span className="min-w-0 font-mono text-[12.5px] [overflow-wrap:anywhere]">
                                            {address}
                                        </span>
                                    </label>
                                ))}
                            </div>
                            {more > 0 && (
                                <p className="mt-2 text-[12px] leading-4 text-fg-muted">
                                    {plural(more, 'more address', 'more addresses')} not in this list.
                                </p>
                            )}
                        </fieldset>
                    )}
                    <div className="grid gap-2 sm:grid-cols-2 sm:gap-2.5">
                        <Outcome name="Now" says={say.now} site={site} passes={false} />
                        <Outcome name="After" says={say.after} site={site} passes />
                    </div>
                    <ul className="flex flex-col gap-2.5">
                        {/* Scripts are the largest thing to give up, so that comes first. */}
                        {say.never && (
                            <Fact mark={<Alert size={16} aria-hidden="true" className="text-attention-fg" />}>
                                {say.risk}
                            </Fact>
                        )}
                        <Fact mark={<Shield size={16} aria-hidden="true" />}>
                            {say.only} {say.never}
                            {asked.still && (
                                <>
                                    {' '}
                                    So do files such as <Name>{asked.still}</Name>, as on every site.
                                </>
                            )}
                        </Fact>
                        {!say.never && <Fact mark={<Key size={16} aria-hidden="true" />}>{say.risk}</Fact>}
                        <Fact mark={<Rollback size={16} aria-hidden="true" />}>You can undo it on this page.</Fact>
                    </ul>
                    <FormAlert messages={save.refusedAt('dialog')} />
                    <ActionBar cancel={close} busy={save.busy}>
                        <Button
                            disabled={every.length > 0 && chosen.length === 0}
                            loading={save.busy}
                            loadingText="Saving"
                            onClick={() =>
                                save.allow(allow.what === 'address' ? { ...allow, addresses: chosen } : allow, onClose)
                            }
                        >
                            Allow
                        </Button>
                    </ActionBar>
                </div>
            )}
        </Dialog>
    );
}

function Outcome({ name, says, site, passes }: { name: string; says: string; site: SiteDetail; passes: boolean }) {
    return (
        <div className={cn('rounded-[10px] border p-3', passes ? 'border-success-line' : 'border-line')}>
            <h3 className="mb-2.5 text-[12px] leading-4 font-medium text-fg-muted">{name}</h3>
            <SmallWay site={site} passes={passes} />
            <p className="mt-2.5 text-[12.5px] leading-[18px] text-pretty">{says}</p>
        </div>
    );
}

/** Raises a limit, beside what the busiest visitors needed. */
export function RaiseDialog({
    check,
    protection,
    seen,
    save,
    onClose,
}: {
    check?: ProtectionLimit;
    protection: SiteProtection;
    seen?: ProtectionSeen;
    save: ProtectionSave;
    onClose: () => void;
}) {
    const close = () => {
        save.forget();
        onClose();
    };
    return (
        <Dialog
            open={check !== undefined}
            onClose={close}
            locked={save.busy}
            title={check === 'sign_in' ? 'Raise the sign-in limit' : 'Raise the limit of the whole site'}
            description={
                check === 'sign_in'
                    ? 'How many tries one visitor may make in a minute.'
                    : 'How many requests one visitor may send in a minute.'
            }
            className="w-[min(480px,calc(100vw-2rem))]"
        >
            {check && <RaiseForm check={check} protection={protection} seen={seen} save={save} onClose={close} />}
        </Dialog>
    );
}

const BUSIEST = 5;

function RaiseForm({
    check,
    protection,
    seen,
    save,
    onClose,
}: {
    check: ProtectionLimit;
    protection: SiteProtection;
    seen?: ProtectionSeen;
    save: ProtectionSave;
    onClose: () => void;
}) {
    const { per_minute: now, steps } = protection.limits[check];
    const busiest = (seen?.bars?.check === check ? seen.busiest : []).toSorted((a, b) => b.most - a.most);
    const [value, setValue] = useState(() => stepFor(steps, now, busiest[0]?.most ?? 0));
    const under = busiest.filter(({ most }) => most <= value).length;
    const id = useId();
    const scale = Math.max(value, busiest[0]?.most ?? 0) * 1.08;
    const at = (number: number) => `${(number / scale) * 100}%`;
    return (
        <div className="flex flex-col gap-4">
            <div className="rounded-[10px] border border-line px-4 py-3.5">
                <div className="flex items-center justify-between gap-3">
                    <div className="min-w-0">
                        <p className="text-[13px] leading-5 font-medium">Limit</p>
                        <p className="text-[12px] leading-4 text-fg-muted">
                            {formatNumber(now)} now, {formatNumber(steps.at(-1))} at most
                        </p>
                    </div>
                    <LimitStepper
                        first
                        label={check === 'sign_in' ? 'Sign-in tries in a minute' : 'Requests in a minute'}
                        value={value}
                        steps={steps}
                        least={steps.find((step) => step > now) ?? now}
                        disabled={save.busy}
                        onChange={setValue}
                    />
                </div>
                {busiest.length > 0 && (
                    <div className="mt-4">
                        <h3 id={id} className="mb-1.5 text-[12px] leading-4 font-normal text-fg-muted">
                            Most {wordOf(check)} in a minute today
                        </h3>
                        <div className="relative pb-[22px]">
                            <ul aria-labelledby={id}>
                                {busiest.slice(0, BUSIEST).map(({ address, most }) => (
                                    <li
                                        key={address}
                                        className="grid h-[30px] grid-cols-[132px_minmax(0,1fr)_44px] items-center"
                                    >
                                        <span title={address} className="truncate pr-2 font-mono text-[12px]">
                                            {address}
                                        </span>
                                        <span aria-hidden="true" className="relative h-2">
                                            <i
                                                className="absolute inset-y-0 left-0 rounded-[4px] bg-cell-neutral"
                                                style={{ width: at(most) }}
                                            />
                                        </span>
                                        <span className="num text-right text-[12.5px]">{formatNumber(most)}</span>
                                    </li>
                                ))}
                            </ul>
                            <div
                                aria-hidden="true"
                                className="pointer-events-none absolute inset-y-0 right-[44px] left-[132px] text-[11.5px] leading-4 whitespace-nowrap text-fg-muted"
                            >
                                <Line at={at(now)} className="bg-attention-emphasis">
                                    <span className="absolute top-full right-0 pt-1">now {formatNumber(now)}</span>
                                </Line>
                                <Line at={at(value)} className="bg-success-emphasis">
                                    <span className="absolute top-full left-0 pt-1">{formatNumber(value)}</span>
                                </Line>
                            </div>
                        </div>
                        {busiest.length > BUSIEST && (
                            <p className="mt-1.5 text-[12px] leading-4 text-fg-muted">
                                The busiest {BUSIEST} of {formatNumber(busiest.length)}.
                            </p>
                        )}
                    </div>
                )}
            </div>
            <ul className="flex flex-col gap-2.5">
                {busiest.length > 0 && (
                    <Fact
                        mark={
                            under === busiest.length ? (
                                <Check size={16} aria-hidden="true" className="text-success-fg" />
                            ) : (
                                <Shield size={16} aria-hidden="true" />
                            )
                        }
                    >
                        {under === busiest.length
                            ? busiest.length === 1
                                ? 'This address stays under it.'
                                : `All ${formatNumber(busiest.length)} addresses stay under it.`
                            : `${formatNumber(under)} of ${plural(busiest.length, 'address', 'addresses')} ${under === 1 ? 'stays' : 'stay'} under it.`}
                    </Fact>
                )}
                <Fact mark={<Shield size={16} aria-hidden="true" />}>{sayLimit(value)}.</Fact>
                <Fact mark={<Key size={16} aria-hidden="true" />}>
                    {check === 'sign_in'
                        ? `Somebody who guesses passwords gets ${formatNumber(value)} tries in a minute too.`
                        : `Somebody who wants to slow your site down gets ${formatNumber(value)} requests in a minute too.`}
                </Fact>
            </ul>
            <FormAlert messages={save.refusedAt('dialog')} />
            <ActionBar cancel={onClose} busy={save.busy}>
                <Button
                    disabled={value <= now}
                    loading={save.busy}
                    loadingText="Saving"
                    onClick={() => save.put('dialog', { [check]: { per_minute: value } }, onClose)}
                >
                    Raise to {formatNumber(value)}
                </Button>
            </ActionBar>
        </div>
    );
}

function Line({ at, className, children }: { at: string; className: string; children: ReactNode }) {
    return (
        <span className={cn('absolute top-0 bottom-5 w-0.5 rounded-full', className)} style={{ left: at }}>
            {children}
        </span>
    );
}
