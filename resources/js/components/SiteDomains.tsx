import { router, useForm } from '@inertiajs/react';
import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { ConfirmButton } from '@/components/Actions';
import { ArrivalCard, ArrivalRow } from '@/components/arrival/ArrivalCard';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { CertificateTimes, certificateText } from '@/components/CertificateReason';
import { CheckboxCard } from '@/components/Checkbox';
import { Dialog } from '@/components/Dialog';
import { Choice, Field, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Plus, Trash } from '@/components/icons';
import { Menu, type MenuItem } from '@/components/Menu';
import { SheetActions, SettingRow } from '@/components/PhoneRows';
import { MAX_ALIASES, wwwCounterpart } from '@/components/SiteSettingsFields';
import { RecordsToAdd } from '@/components/SiteSource';
import { StateLine } from '@/components/StateLine';
import { StatusMark } from '@/components/StatusLed';
import { GuideLink } from '@/components/GuideLink';
import { Time } from '@/components/Time';
import { useOpening, type Opened } from '@/hooks/useOpening';
import { repoDocs } from '@/lib/guides';
import { useNow } from '@/hooks/useNow';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { panelJson } from '@/lib/panelHttp';
import { DefaultSiteRow } from '@/components/visitors/DefaultSite';
import type { Tone } from '@/lib/status';
import { checkDomain, domainFrom } from '@/lib/validate';
import type { DomainCheck, DomainRole, SiteArrival, SiteDetail, SiteDomains } from '@/types/models';

const EVERY = 15_000;
/** How long a failed change stays on the page. */
const FAILED_FOR = 24 * 60 * 60_000;

/** The check is as good as it gets, so there is nothing to wait for. */
const settled = (check: DomainCheck | undefined) =>
    check?.state === 'live' || check?.state === 'proxied' || check?.state === 'refused';

/** Why a domain cannot be the main one now. The panel refuses it too. */
export function notMain(check: DomainCheck | undefined): string | undefined {
    if (check?.hidden) {
        return 'Cloudflare hides which server it leads to. Set its record there to “DNS only” first.';
    }
    return settled(check) ? undefined : 'Possible as soon as the domain is live.';
}

/** Asks what visitors of each domain meet, again and again while one of them is not live. */
function useDomainChecks(siteId: string, names: string[], active: boolean) {
    const [checks, setChecks] = useState<Record<string, DomainCheck>>({});
    const [failed, setFailed] = useState(false);
    const [checking, setChecking] = useState(false);
    const key = names.join(' ');

    const check = useCallback(
        async (signal?: AbortSignal) => {
            setChecking(true);
            try {
                const seen = await panelJson<DomainCheck[]>({ method: 'get', url: `/sites/${siteId}/domains`, signal });
                if (signal?.aborted) return;
                setChecks(Object.fromEntries(seen.map((one) => [one.name, one])));
                setFailed(false);
            } catch {
                if (!signal?.aborted) setFailed(true);
            } finally {
                if (!signal?.aborted) setChecking(false);
            }
        },
        [siteId],
    );

    useEffect(() => {
        if (!active) return;
        const controller = new AbortController();
        void check(controller.signal);
        return () => controller.abort();
    }, [active, check, key]);

    const waiting = active && names.some((name) => !settled(checks[name]));
    useEffect(() => {
        if (!waiting) return;
        const controller = new AbortController();
        const again = () => {
            if (!document.hidden) void check(controller.signal);
        };
        const timer = window.setInterval(again, EVERY);
        // Somebody comes back from the page of their DNS company.
        window.addEventListener('focus', again);
        return () => {
            controller.abort();
            window.clearInterval(timer);
            window.removeEventListener('focus', again);
        };
    }, [waiting, check]);

    return { checks, failed, checking, again: () => void check() };
}

export function domainLook(
    check: DomainCheck | undefined,
    failed = false,
): { tone: Tone; label: string; help?: string } {
    if (!check) return failed ? { tone: 'neutral', label: 'Couldn’t check' } : { tone: 'neutral', label: 'Checking…' };
    switch (check.state) {
        case 'live':
            return { tone: 'ok', label: 'Live' };
        case 'proxied':
            return { tone: 'ok', label: `Live, behind ${check.behind === 'cloudflare' ? 'Cloudflare' : 'a proxy'}` };
        case 'waiting':
            return {
                tone: 'neutral',
                label: 'Waiting for DNS',
                help: `Add ${check.records.length > 1 ? 'these records' : 'this record'} at the company where you bought the domain. It can take a few minutes until it works.`,
            };
        case 'elsewhere': {
            // A proxy answers with its own addresses only.
            const all = check.wrong.length === check.addresses.length;
            return {
                tone: 'warn',
                label: all ? 'Leads somewhere else' : 'Also leads somewhere else',
                help: `${check.advice ?? ''}${all ? ' Behind a proxy, turn the proxy off until the domain is live.' : ''}`,
            };
        }
        case 'circles':
            return {
                tone: 'warn',
                label: 'Goes in circles',
                help: 'Visitors see “too many redirects”. The likely cause is one setting at Cloudflare. Set the encryption mode there to “Full (strict)”. If it is set already, look for a redirect rule there.',
            };
        case 'certificate':
            if (check.certificate) {
                return {
                    ...(check.certificate.waits
                        ? { tone: 'info', label: 'Certificate on its way' }
                        : {
                              tone: 'warn',
                              label: check.certificate.expired ? 'Certificate expired' : 'No certificate yet',
                          }),
                    help: certificateText(check.certificate),
                };
            }
            if (check.behind === 'cloudflare') {
                return {
                    tone: 'warn',
                    label: 'No certificate yet',
                    help: 'Your server gets one when nothing stands in between. Set the record at Cloudflare to “DNS only”. When Sokmo shows “Live” here, turn the proxy on again.',
                };
            }
            return {
                tone: 'info',
                label: 'Certificate on its way',
                help: 'The DNS record is right. The certificate usually takes a minute. If it takes longer, check that ports 80 and 443 of the server are open.',
            };
        case 'refused':
            if (check.hidden) {
                return {
                    tone: 'warn',
                    label: 'An app refuses it',
                    help: 'The answer through Cloudflare is HTTP 400, and Cloudflare hides which server gave it. Set the record there to “DNS only” to see where it leads.',
                };
            }
            return {
                tone: 'warn',
                label: 'The app refuses it',
                help: 'It leads here, but the app answers only the domain in APP_URL (HTTP 400). Let it redirect, or make it the main domain.',
            };
        case 'unknown':
            return { tone: 'neutral', label: 'The DNS did not answer', help: 'Sokmo tries again by itself.' };
    }
}

export function domainMoves(change: SiteDomains['change']) {
    return change?.state === 'queued' || change?.state === 'running' || change?.state === 'unknown';
}

function DomainProgress({ change }: { change: NonNullable<SiteDomains['change']> }) {
    if (change.state === 'unknown')
        return <StateLine tone="neutral" title="Unknown" text="Update Sokmo to see how the domain change went." />;
    return (
        <Banner title={`Changing the main domain to ${change.to}`} role="status">
            {change.from} stays the main domain until {change.to} answers.
        </Banner>
    );
}

/** Every domain of a site: which one is the main one, what the others do, whether each works, and how visitors arrive. */
export function SiteDomainsCard({
    site,
    domains,
    arrival,
    canManage,
}: {
    site: SiteDetail;
    domains?: SiteDomains;
    arrival?: SiteArrival;
    canManage: boolean;
}) {
    const others = domains?.others ?? [];
    const names = [site.domain, ...others.map((other) => other.name)];
    const { checks, failed, checking, again } = useDomainChecks(site.id, names, canManage && Boolean(domains));
    // The check saw something new in front of a domain, and the panel has stored it.
    const moved = arrival?.domains.some(
        ({ name, behind }) => (checks[name]?.behind ?? null) !== behind && checks[name],
    );
    useEffect(() => {
        if (moved) router.reload({ only: ['arrival'] });
    }, [checks, moved]);
    const [adding, setAdding] = useState(false);
    const [next, setNext] = useState<string | null>(null);
    const [removing, setRemoving] = useState<string | null>(null);
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string>();
    const change = domains?.change;
    const moving = domainMoves(change);
    const now = useNow(60_000);
    const justFailed =
        change?.state === 'failed' && change.from === site.domain && now - Date.parse(change.at) < FAILED_FOR;
    const news = Boolean(error) || moving || justFailed || Boolean(change?.can_undo && canManage);
    const rows = !useRoomy() && canManage;
    const stuck = [site.domain, ...others.map(({ name }) => name)].find((name) => inGuide(checks[name]));

    const send = (method: 'put' | 'delete', url: string, data = {}) =>
        router.visit(`/sites/${site.id}/${url}`, {
            method,
            data,
            preserveScroll: true,
            onStart: () => {
                setBusy(true);
                setError(undefined);
            },
            onError: (errors) => setError(Object.values(errors)[0]),
            onFinish: () => {
                setBusy(false);
                setRemoving(null);
            },
        });

    const roleItem = (name: string, role: DomainRole): MenuItem =>
        role === 'redirect'
            ? {
                  label: 'Show the same site',
                  icon: 'site',
                  detail: `Visitors stay on ${name}.`,
                  disabled: busy || moving,
                  onSelect: () => send('put', `domains/${name}`, { role: 'serve' }),
              }
            : {
                  label: 'Redirect to the main domain',
                  icon: 'link',
                  detail: `Visitors land on ${site.domain}.`,
                  disabled: busy || moving,
                  onSelect: () => send('put', `domains/${name}`, { role: 'redirect' }),
              };

    /** What a phone offers in the sheet of a domain. */
    const sheetItems = (name: string, role: DomainRole | undefined, close: () => void): MenuItem[] => {
        const check = checks[name];
        const ready = settled(check) && !check?.hidden;
        const after = (item: MenuItem): MenuItem => ({
            ...item,
            onSelect: () => {
                close();
                item.onSelect();
            },
        });
        return [
            ...(ready || (!check && !failed)
                ? []
                : [
                      {
                          label: checking ? 'Checking' : 'Check again',
                          icon: 'refresh' as const,
                          disabled: checking,
                          onSelect: again,
                      },
                  ]),
            ...(role
                ? [
                      after({
                          label: 'Make main',
                          icon: 'domain' as const,
                          detail: notMain(check),
                          disabled: !ready || moving,
                          onSelect: () => setNext(name),
                      }),
                      after(roleItem(name, role)),
                      after({
                          label: 'Remove',
                          icon: Trash,
                          danger: true,
                          disabled: busy || moving,
                          onSelect: () => setRemoving(name),
                      }),
                  ]
                : []),
        ];
    };

    return (
        <>
            <Card as="section" aria-labelledby="site-domains-title">
                <CardHeader
                    id="site-domains-title"
                    title="Domains"
                    icon="domain"
                    actions={
                        canManage && (
                            <Button
                                size="sm"
                                variant="default"
                                icon={Plus}
                                aria-haspopup="dialog"
                                disabled={moving || others.length >= MAX_ALIASES}
                                onClick={() => setAdding(true)}
                            >
                                Add domain
                            </Button>
                        )
                    }
                />
                {news && (
                    <div className="flex flex-col gap-3 px-4 py-3">
                        <FormAlert messages={[error]} />
                        {moving && change && <DomainProgress change={change} />}
                        {justFailed && change && (
                            <Banner tone="danger" title={`${change.to} did not become the main domain`}>
                                {change.error}
                            </Banner>
                        )}
                        {change?.can_undo && canManage && (
                            <Banner
                                tone="success"
                                title={`${change.to} is the main domain`}
                                actions={
                                    <ConfirmButton
                                        size="sm"
                                        question={`Go back to ${change.from}?`}
                                        description={
                                            <span className="[overflow-wrap:anywhere]">
                                                {change.from} becomes the main domain again
                                                {change.app_url && ', also in APP_URL'}. The app restarts once.
                                            </span>
                                        }
                                        confirmLabel="Go back"
                                        confirmVariant="primary"
                                        busy={busy}
                                        onConfirm={() => send('delete', 'main-domain')}
                                    >
                                        Undo
                                    </ConfirmButton>
                                }
                            >
                                Changed from {change.from} <Time at={change.at} />.
                            </Banner>
                        )}
                    </div>
                )}
                <ul className={cn('divide-y divide-line-muted', news && 'border-t border-line-muted')}>
                    {rows &&
                        [{ name: site.domain, role: undefined }, ...others].map(({ name, role }) => (
                            <li key={name}>
                                <DomainSheet name={name} role={role} check={checks[name]} failed={failed}>
                                    {(close) => (
                                        <SheetActions
                                            visit={{ label: 'Open the domain', href: `https://${name}` }}
                                            items={sheetItems(name, role, close)}
                                        />
                                    )}
                                </DomainSheet>
                            </li>
                        ))}
                    {!rows && (
                        <DomainRow
                            name={site.domain}
                            main
                            check={checks[site.domain]}
                            failed={failed}
                            showState={canManage}
                            guide={site.domain === stuck}
                        >
                            {canManage && (
                                <CheckAgain check={checks[site.domain]} failed={failed} busy={checking} again={again} />
                            )}
                        </DomainRow>
                    )}
                    {(rows ? [] : others).map(({ name, role }) => {
                        const check = checks[name];
                        const why = notMain(check);
                        const ready = !why;
                        const items: MenuItem[] = [
                            ...(ready
                                ? []
                                : [
                                      {
                                          label: 'Make main',
                                          icon: 'domain' as const,
                                          detail: why,
                                          disabled: true,
                                          onSelect: () => {},
                                      },
                                  ]),
                            roleItem(name, role),
                            {
                                label: 'Remove',
                                icon: Trash,
                                danger: true,
                                disabled: busy || moving,
                                onSelect: () => setRemoving(name),
                            },
                        ];
                        return (
                            <DomainRow
                                key={name}
                                name={name}
                                role={role}
                                main={false}
                                check={check}
                                failed={failed}
                                showState={canManage}
                                guide={name === stuck}
                                menu={canManage && <Menu label={`More actions for ${name}`} items={items} />}
                            >
                                {canManage && (
                                    <>
                                        <CheckAgain check={check} failed={failed} busy={checking} again={again} />
                                        {ready && (
                                            <Button
                                                size="sm"
                                                variant="default"
                                                aria-haspopup="dialog"
                                                disabled={moving}
                                                onClick={() => setNext(name)}
                                            >
                                                Make main
                                                <span className="sr-only">: {name}</span>
                                            </Button>
                                        )}
                                    </>
                                )}
                            </DomainRow>
                        );
                    })}
                </ul>
                <DefaultSiteRow site={site} />
                {arrival && canManage && <CloudflareMode arrival={arrival} checks={rows ? {} : checks} />}
                {arrival && canManage && <ArrivalRow site={site} arrival={arrival} />}
                {domains && (
                    <>
                        <AddDomain
                            open={adding}
                            close={() => setAdding(false)}
                            site={site}
                            taken={names}
                            key={`add-${names.length}`}
                        />
                        <MakeMain
                            site={site}
                            domains={domains}
                            to={next}
                            refused={next !== null && checks[next]?.state === 'refused'}
                            close={() => setNext(null)}
                        />
                    </>
                )}
                <Dialog
                    open={removing !== null}
                    onClose={() => setRemoving(null)}
                    title={`Remove ${removing ?? 'this domain'}?`}
                    description="Its visitors do not reach this site any more. The DNS record stays with you."
                    locked={busy}
                >
                    <ActionBar cancel={() => setRemoving(null)} busy={busy} focusCancel>
                        <Button
                            variant="destructive"
                            loading={busy}
                            loadingText="Removing"
                            onClick={() => send('delete', `domains/${removing}`)}
                        >
                            Remove domain
                        </Button>
                    </ActionBar>
                </Dialog>
            </Card>
            {arrival && <ArrivalCard site={site} arrival={arrival} canManage={canManage} />}
        </>
    );
}

/** One line for all domains that go through Cloudflare. In `checks`, one that goes in circles says it already. */
function CloudflareMode({ arrival, checks }: { arrival: SiteArrival; checks: Record<string, DomainCheck> }) {
    const said = arrival.domains.some(({ name }) => checks[name]?.state === 'circles');
    if (said || !arrival.domains.some(({ behind }) => behind === 'cloudflare')) return null;
    return (
        <div className="flex min-h-11 items-center gap-3 border-t border-line-muted px-4 py-2 text-[12px] leading-4 text-fg-muted">
            <p className="min-w-0 flex-1 text-pretty">
                Once the server has a certificate, set the encryption mode at Cloudflare to “Full (strict)”.
            </p>
            <a
                href={repoDocs.cloudflare}
                target="_blank"
                rel="noreferrer"
                className="tap-compact shrink-0 rounded-sm text-[12.5px] text-accent-fg underline-offset-4 hover:underline pointer-coarse:-my-2.5 pointer-coarse:py-2.5"
            >
                Why<span className="sr-only"> Cloudflare needs this mode</span>
            </a>
        </div>
    );
}

function CheckAgain({
    check,
    failed,
    busy,
    again,
}: {
    check?: DomainCheck;
    failed: boolean;
    busy: boolean;
    again: () => void;
}) {
    if ((settled(check) && !check?.hidden) || (!check && !failed)) return null;
    return (
        <Button size="sm" variant="invisible" loading={busy} onClick={again}>
            Check again
        </Button>
    );
}

const needsRecord = (check: DomainCheck | undefined) => check?.state === 'waiting' || check?.state === 'elsewhere';

/** The guide lists these states. A new certificate comes by itself, and what Cloudflare hides is not in there. */
const inGuide = (check: DomainCheck | undefined) => needsRecord(check) || (check?.state === 'refused' && !check.hidden);

/** A domain on a phone: its state in the row, the DNS records and what can be done in a sheet. */
function DomainSheet({
    name,
    role,
    check,
    failed,
    children,
}: {
    name: string;
    /** Missing for the main domain. */
    role?: DomainRole;
    check?: DomainCheck;
    failed: boolean;
    children: (close: () => void) => ReactNode;
}) {
    const look = domainLook(check, failed);
    const does = !role ? 'Main domain' : role === 'redirect' ? 'Redirects to the main domain' : 'Shows the same site';
    return (
        <SettingRow
            mono="name"
            mark={<StatusMark tone={look.tone} />}
            name={name}
            note={`${role ? (role === 'redirect' ? 'Redirects' : 'Same site') : 'Main'} · ${look.label}`}
            about={
                <span role="status" className="inline-flex flex-wrap items-center gap-x-1.5">
                    <StatusMark tone={look.tone} />
                    {look.label} · {does}
                </span>
            }
        >
            {(close) => (
                <>
                    {look.help && (
                        <div className="text-[12.5px] leading-relaxed text-fg-muted">
                            <p className="[overflow-wrap:anywhere]">{look.help}</p>
                            {check?.certificate && <CertificateTimes reason={check.certificate} className="mt-1" />}
                            {needsRecord(check) && check && <RecordsToAdd {...check} />}
                            {inGuide(check) && <GuideLink to="domain-not-live" className="mt-2 flex" />}
                        </div>
                    )}
                    {children(close)}
                </>
            )}
        </SettingRow>
    );
}

function DomainRow({
    name,
    main,
    role,
    check,
    failed,
    showState,
    guide = false,
    menu,
    children,
}: {
    name: string;
    main: boolean;
    role?: DomainRole;
    check?: DomainCheck;
    failed: boolean;
    showState: boolean;
    /** Only the first domain with a problem has the link to the guide. */
    guide?: boolean;
    menu?: ReactNode;
    children?: ReactNode;
}) {
    const look = domainLook(check, failed);
    return (
        <li className="flex flex-col gap-2 px-4 py-3">
            <div className="flex flex-wrap items-center justify-end gap-x-3 gap-y-2">
                <div className="flex min-w-0 flex-[1_1_220px] flex-col gap-1">
                    <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                        <a
                            href={`https://${name}`}
                            target="_blank"
                            rel="noreferrer"
                            className="tap-compact min-w-0 font-mono text-[12.5px] text-fg [overflow-wrap:anywhere] hover:underline"
                        >
                            {name}
                        </a>
                        {main && (
                            <span className="rounded-full border border-line-strong px-1.5 text-[11px] text-fg-2">
                                Main
                            </span>
                        )}
                    </div>
                    <p className="flex flex-wrap items-center gap-x-2 text-[12px] leading-normal text-fg-muted">
                        {showState && (
                            <span role="status" className="inline-flex items-center gap-1.5 text-fg-2">
                                <StatusMark tone={look.tone} />
                                {look.label}
                            </span>
                        )}
                        {role && (
                            <span>{role === 'redirect' ? 'Redirects to the main domain' : 'Shows the same site'}</span>
                        )}
                    </p>
                </div>
                {(children || menu) && (
                    <div className="flex shrink-0 items-center gap-2">
                        {children}
                        {menu}
                    </div>
                )}
            </div>
            {showState && look.help && (
                <div className="text-[12px] leading-relaxed text-fg-muted">
                    <p className="prose-width [overflow-wrap:anywhere]">{look.help}</p>
                    {check?.certificate && <CertificateTimes reason={check.certificate} className="mt-0.5" />}
                    {needsRecord(check) && check && <RecordsToAdd {...check} />}
                    {guide && <GuideLink to="domain-not-live" className="mt-2 flex" />}
                </div>
            )}
        </li>
    );
}

function AddDomain({
    open,
    close,
    site,
    taken,
}: {
    open: boolean;
    close: () => void;
    site: SiteDetail;
    taken: string[];
}) {
    const form = useForm<{ domain: string; role: DomainRole }>({ domain: '', role: 'redirect' });
    const input = useRef<HTMLInputElement>(null);
    const twin = wwwCounterpart(site.domain);

    function submit(event: FormEvent) {
        event.preventDefault();
        const domain = domainFrom(form.data.domain);
        const problem =
            checkDomain(domain) ?? (taken.includes(domain) ? 'This site has this domain already.' : undefined);
        if (problem) {
            form.setError('domain', problem);
            input.current?.focus();
            return;
        }
        form.transform((data) => ({ ...data, domain }));
        form.post(`/sites/${site.id}/domains`, {
            preserveScroll: true,
            onSuccess: close,
            onError: () => input.current?.focus(),
        });
    }

    return (
        <Dialog
            open={open}
            onClose={close}
            title="Add a domain"
            description="Sokmo then shows the DNS record it needs, and gets the certificate by itself."
            locked={form.processing}
        >
            <form noValidate onSubmit={submit} className="flex flex-col gap-4">
                <Field label="Domain" error={form.errors.domain}>
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            ref={input}
                            id={id}
                            mono
                            data-autofocus
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            placeholder="shop.example.com"
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            value={form.data.domain}
                            onChange={({ target }) => {
                                form.clearErrors('domain');
                                form.setData('domain', target.value);
                            }}
                        />
                    )}
                </Field>
                {!taken.includes(twin) && !form.data.domain && (
                    <div className="-mt-2 flex justify-end">
                        <Button
                            size="sm"
                            variant="invisible"
                            className="max-w-full"
                            onClick={() => form.setData('domain', twin)}
                        >
                            {site.domain.startsWith('www.') ? 'Use it without www' : 'Use the www address'}
                        </Button>
                    </div>
                )}
                <Choice<DomainRole>
                    legend="What visitors of this domain get"
                    name="role"
                    value={form.data.role}
                    onChange={(role) => form.setData('role', role)}
                    options={[
                        {
                            value: 'redirect',
                            label: 'Go to the main domain',
                            description: 'Suggested: one address for people and search engines.',
                        },
                        {
                            value: 'serve',
                            label: 'See the same site',
                            description:
                                site.runtime === 'php'
                                    ? 'They stay on this domain.'
                                    : 'They stay on this domain. The app has to allow it: Laravel answers the domain in APP_URL and those below it.',
                        },
                    ]}
                />
                <ActionBar cancel={close} busy={form.processing}>
                    <Button type="submit" loading={form.processing} loadingText="Adding">
                        Add domain
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}

interface MainChange {
    site: SiteDetail;
    domains: SiteDomains;
    to: string;
    refused: boolean;
}

export function MakeMain({
    to,
    close,
    ...about
}: Omit<MainChange, 'to'> & {
    /** Null closes it. */
    to: string | null;
    close: () => void;
}) {
    const { open, shown, round, opened } = useOpening(to !== null && { ...about, to }, close);
    return (
        <Dialog
            open={open}
            onClose={opened.close}
            title={`Make ${shown?.to} the main domain?`}
            description={
                <span className="[overflow-wrap:anywhere]">
                    Sokmo changes over only when {shown?.to} answers. If it does not, {shown?.site.domain} stays. The
                    app restarts once, so visitors may wait a few seconds.
                </span>
            }
            locked={opened.busy}
        >
            {shown && <MainForm key={round} {...shown} {...opened} />}
        </Dialog>
    );
}

function MainForm({ site, domains, to, refused, busy, setBusy, close }: MainChange & Opened) {
    const from = site.domain;
    // Before agent 0.15.0, browsers kept the redirect of `www` for good, also when it is none any more.
    const remembered = to === `www.${from}` || from === `www.${to}`;
    // Laravel for Rust and Go answer the domain in APP_URL and those below it.
    const refusesOld = site.runtime !== 'php' && !from.endsWith(`.${to}`);
    const form = useForm<{ domain: string; old_role: DomainRole; app_url: boolean }>({
        domain: to,
        old_role: remembered ? 'serve' : 'redirect',
        app_url:
            (domains.app_url === 'main' && !(remembered && refusesOld)) || (refused && domains.app_url === 'other'),
    });

    return (
        <form
            className="flex flex-col gap-4 text-[12.5px]"
            onSubmit={(event) => {
                event.preventDefault();
                form.put(`/sites/${site.id}/main-domain`, {
                    preserveScroll: true,
                    onStart: () => setBusy(true),
                    onSuccess: close,
                    onFinish: () => setBusy(false),
                });
            }}
        >
            {domains.needs_agent && (
                <Banner tone="warning">Switch the server to the Sokmo agent first, under Access on its page.</Banner>
            )}
            <Choice<DomainRole>
                legend={<span className="[overflow-wrap:anywhere]">What happens to {from}</span>}
                name="old_role"
                value={form.data.old_role}
                autoFocus
                onChange={(role) => form.setData('old_role', role)}
                options={[
                    {
                        value: 'redirect',
                        label: 'It redirects',
                        description: remembered ? 'Old links keep working.' : 'Suggested: old links keep working.',
                    },
                    {
                        value: 'serve',
                        label: 'It shows the site too',
                        description: remembered
                            ? 'Suggested: visitors stay on the old domain.'
                            : 'Visitors stay on the old domain.',
                    },
                ]}
            />
            {remembered && (
                <p
                    className={cn(
                        'prose-width [overflow-wrap:anywhere]',
                        form.data.old_role === 'redirect' ? 'text-attention-fg' : 'text-fg-muted',
                    )}
                >
                    Browsers may remember that {to} led to {from}. If {from} redirects now, those visitors go round in
                    circles.
                </p>
            )}
            {domains.app_url !== 'missing' && (
                <CheckboxCard
                    checked={form.data.app_url}
                    onCheckedChange={(checked) => form.setData('app_url', checked)}
                    label="Change APP_URL too"
                    description={
                        form.data.old_role === 'serve' && refusesOld
                            ? `With ${to} in APP_URL, the app refuses visitors of ${from}, unless its code allows them.`
                            : domains.app_url === 'other'
                              ? 'APP_URL has a different domain now. The app uses it for links in emails and for sign-in.'
                              : 'The app uses it for links in emails and for sign-in. Only the domain in it changes.'
                    }
                />
            )}
            <FormAlert messages={Object.values(form.errors)} />
            <ActionBar cancel={close} busy={busy}>
                <Button type="submit" disabled={domains.needs_agent} loading={busy} loadingText="Checking">
                    Make main
                </Button>
            </ActionBar>
        </form>
    );
}
