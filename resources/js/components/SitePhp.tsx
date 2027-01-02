import { router, useForm } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { PartMark } from '@/components/icons/Chips';
import { OutputLines } from '@/components/OutputLines';
import { StatusPill } from '@/components/Badge';
import { PhpSteps } from '@/components/php/PhpSteps';
import { useLookup } from '@/components/SiteSource';
import { StateLine } from '@/components/StateLine';
import { VersionList } from '@/components/VersionList';
import { useNow } from '@/hooks/useNow';
import { useOpening, type Opened } from '@/hooks/useOpening';
import { cn } from '@/lib/cn';
import { formatChoice, formatList } from '@/lib/format';
import type { SiteDetail, SitePhp } from '@/types/models';

/** How long a failed change stays on the page. */
const FAILED_FOR = 24 * 60 * 60_000;

export function phpMoves(php: SitePhp | null | undefined): boolean {
    return php?.change?.state === 'queued' || php?.change?.state === 'running';
}

function phpRemoves(php: SitePhp | null | undefined): boolean {
    const state = php?.change?.leftover?.state;
    return state === 'queued' || state === 'removing';
}

/** Whether the server works on a PHP version for this site. */
export function phpWorks(php: SitePhp | null | undefined): boolean {
    return phpMoves(php) || phpRemoves(php);
}

export function unknownPhpChange(php?: SitePhp | null) {
    return php?.change?.state === 'unknown' && !php.change.finished_at;
}

type Changed = NonNullable<NonNullable<SitePhp['change']>['extensions']>;

/** The start of a sentence about a change of extensions, such as "Adding imagick to shop". */
function extending({ added, removed, again, longer }: Changed, site: string): string {
    if (again) return `Bringing ${formatList(again)} back on ${site}`;
    if (longer) return `Keeping ${formatList(longer)} on ${site} for longer`;
    if (added.length === 0) return `Removing ${formatList(removed)} from ${site}`;
    return `Adding ${formatList(added)} to ${site}`;
}

function notExtended({ added, removed, again, longer }: Changed): string {
    if (again) return `${formatList(again)} ${again.length > 1 ? 'are' : 'is'} not back`;
    if (longer) return `The time of ${formatList(longer)} did not change`;
    const names = added.length > 0 ? added : removed;
    return `${formatList(names)} ${names.length > 1 ? 'were' : 'was'} not ${added.length > 0 ? 'added' : 'removed'}`;
}

/** What a person has to know about the version: a change that goes on or failed, and a build for another one. */
export function PhpNews({ php, site, canManage }: { php: SitePhp; site: SiteDetail; canManage: boolean }) {
    const now = useNow(60_000);
    const { change, note, built_for: built, version } = php;
    const moving = phpMoves(php);
    const progress = useRef<HTMLDivElement>(null);
    useEffect(() => {
        if (moving) progress.current?.scrollIntoView({ block: 'nearest' });
    }, [moving]);
    if (unknownPhpChange(php))
        return <StateLine tone="neutral" title="Unknown" text="Update Sokmo to see how the PHP change went." />;
    const removes = phpRemoves(php);
    const recent = now - Date.parse(change?.finished_at ?? change?.started_at ?? '') < FAILED_FOR;
    const failed = change?.state === 'failed' && (recent || removes);
    if (!moving && !failed && !built && !note) return null;
    return (
        <div ref={progress} className="flex scroll-mb-24 flex-col gap-3.5 text-[12.5px]">
            {change && moving && (
                <Card className="flex flex-col gap-3 p-4">
                    <div role="status" className="flex flex-col gap-0.5">
                        <p className="text-[12.5px] font-medium text-fg">
                            {change.extensions
                                ? extending(change.extensions, site.name)
                                : change.settings
                                  ? `Giving ${site.name} the new values`
                                  : `Moving the site from PHP ${change.from} to ${change.to}`}
                        </p>
                        <p className="text-[11.5px] leading-normal text-fg-muted">
                            {change.error ??
                                `${site.status === 'down' ? '' : 'The site keeps answering. '}You can leave this page.`}
                        </p>
                    </div>
                    {!change.settings && !change.extensions && (
                        <PhpPicture site={site.name} from={change.from} to={change.to} tag="Being checked" />
                    )}
                    <OutputLines lines={change.log} live />
                </Card>
            )}
            {change && failed && (
                <>
                    <Banner
                        tone="danger"
                        title={
                            change.extensions
                                ? notExtended(change.extensions)
                                : change.settings
                                  ? 'The values did not change'
                                  : `The site did not move to PHP ${change.to}`
                        }
                    >
                        {change.error}
                    </Banner>
                    {change.leftover && (
                        <Leftover version={change.to} leftover={change.leftover} site={site} canManage={canManage} />
                    )}
                    <OutputLines lines={change.log} live={removes} />
                </>
            )}
            {note && <Banner tone="warning">{note}</Banner>}
            {built && !moving && site.builds_on === 'server' && (
                <Banner tone="info" title={`The live release was built with PHP ${built}`}>
                    The next build on the server uses PHP {version}. Press Deploy now to make it.
                </Banner>
            )}
            {built && !moving && site.builds_on === 'github' && (
                <Banner tone="warning" title={`Your build still uses PHP ${built}`}>
                    <p>
                        Put this line in the build workflow in your repository, so that Composer chooses packages for
                        PHP {version}.
                    </p>
                    <div className="mt-2 flex flex-wrap items-center gap-3 rounded-lg border border-line bg-sunken p-3">
                        <code className="min-w-0 text-fg [overflow-wrap:anywhere]">PHP_VERSION: '{version}'</code>
                        <CopyButton size="sm" className="ml-auto" value={`PHP_VERSION: '${version}'`} />
                    </div>
                </Banner>
            )}
        </div>
    );
}

/** The version that a failed change installed. Nothing is wrong with it, so it is said calmly. */
function Leftover({
    version,
    site,
    leftover: { state, error, server = site.server_name ?? 'the server' },
    canManage,
}: {
    version: string;
    leftover: NonNullable<NonNullable<SitePhp['change']>['leftover']>;
    site: SiteDetail;
    canManage: boolean;
}) {
    const [sending, setSending] = useState(false);
    const [refused, setRefused] = useState<string>();
    const removes = state === 'queued' || state === 'removing';
    const why = refused ?? error;

    function remove() {
        router.delete(`/sites/${site.id}/php-leftover`, {
            preserveScroll: true,
            onStart: () => {
                setSending(true);
                setRefused(undefined);
            },
            onError: (errors) => setRefused(Object.values(errors)[0] ?? 'Couldn’t start the removal.'),
            onFinish: () => setSending(false),
        });
    }

    return (
        <Banner
            role="status"
            tone={state === 'removed' ? 'success' : 'info'}
            actions={
                canManage &&
                state !== 'removed' && (
                    <Button
                        size="sm"
                        variant="default"
                        onClick={remove}
                        loading={sending || removes}
                        loadingText="Removing"
                    >
                        Remove PHP {version}
                    </Button>
                )
            }
        >
            {state === 'removed'
                ? `PHP ${version} is removed from ${server}.`
                : removes
                  ? `Removing PHP ${version} from ${server}. You can leave this page.`
                  : state === 'kept'
                    ? `PHP ${version} is still on ${server}.`
                    : `PHP ${version} is still on ${server}, and nothing uses it.`}
            {why && <span className="mt-0.5 block text-fg-2">{why}</span>}
        </Banner>
    );
}

/** The site and its two versions: the solid line leads to the one it runs, the dashed one to the next. */
export function PhpPicture({ site, from, to, tag }: { site: string; from: string; to: string | null; tag: string }) {
    const box = (version: ReactNode, note: ReactNode, look: string) => (
        <li
            className={cn(
                'flex min-h-11 min-w-0 flex-wrap items-center gap-x-2 gap-y-1 rounded-lg border px-3 py-2 transition-colors duration-200',
                look,
            )}
        >
            <PartMark part="php" size={18} />
            <span className="nums text-[12.5px] leading-4 font-medium text-fg">{version}</span>
            <span className="inline-flex sm:ml-auto">{note}</span>
        </li>
    );
    return (
        <div
            role="group"
            aria-label={
                to
                    ? `${site} runs PHP ${from}. PHP ${to} is checked beside it before the site moves.`
                    : `${site} runs PHP ${from}.`
            }
            className="grid grid-cols-[minmax(4rem,6rem)_1.5rem_minmax(0,1fr)] sm:grid-cols-[minmax(6rem,10rem)_3rem_minmax(0,1fr)]"
        >
            <div className="flex min-w-0 flex-col items-center justify-center gap-1.5 self-center rounded-lg border border-line-strong bg-raised px-2 py-3 text-center">
                <Icon name="site" size={16} className="text-fg-2" />
                <span
                    className="line-clamp-3 text-[12.5px] leading-4 font-medium [overflow-wrap:anywhere] text-fg"
                    title={site}
                >
                    {site}
                </span>
            </div>
            <svg
                viewBox="0 0 100 100"
                preserveAspectRatio="none"
                aria-hidden="true"
                focusable="false"
                className="size-full overflow-visible"
            >
                {to && (
                    <path
                        d="M0 50H50V75H100"
                        fill="none"
                        stroke="var(--color-cell-info)"
                        strokeWidth="2"
                        strokeDasharray="4 4"
                        vectorEffect="non-scaling-stroke"
                    />
                )}
                <path
                    d="M0 50H50V25H100"
                    fill="none"
                    stroke="var(--color-cell-ok)"
                    strokeWidth="2"
                    vectorEffect="non-scaling-stroke"
                />
            </svg>
            <ul className="grid min-w-0 grid-rows-[1fr_1fr] gap-2">
                {box(`PHP ${from}`, <StatusPill tone="ok">In use</StatusPill>, 'border-success-line bg-success-muted')}
                {box(
                    to ? `PHP ${to}` : 'The new version',
                    to && (
                        <StatusPill tone="info" pulse={false}>
                            {tag}
                        </StatusPill>
                    ),
                    'border-dashed border-line-strong',
                )}
            </ul>
        </div>
    );
}

/** What `GET /sites/{site}/php-version` answers. */
interface Refused {
    refused: Array<{ version: string; /** Null: `composer.json` itself. */ blocked_by: string | null }>;
}

interface PhpChange {
    site: SiteDetail;
    php: SitePhp;
    /** The names of those that somebody added to the site. */
    extensions?: string[];
}

export function ChangePhp({ open, close, ...about }: PhpChange & { open: boolean; close: () => void }) {
    const dialog = useOpening(open && about, close);
    return (
        <Dialog
            open={dialog.open}
            onClose={dialog.opened.close}
            locked={dialog.opened.busy}
            size="lg"
            title="Change the PHP version"
            description={`The site stays on PHP ${dialog.shown?.php.version} until the new version works.`}
        >
            {dialog.shown && <PhpForm key={dialog.round} {...dialog.shown} {...dialog.opened} />}
        </Dialog>
    );
}

function PhpForm({ site, php, extensions = [], busy, setBusy, close }: PhpChange & Opened) {
    const others = php.choices.filter((choice) => choice.version !== php.version && choice.state !== 'ended');
    const form = useForm({ version: others.find((choice) => choice.state === 'suggested')?.version ?? '' });
    const [errors, setErrors] = useState<Record<string, string | undefined>>({});
    // Without an answer every version stays, and the server decides.
    const accepted = useLookup<Refused>(`/sites/${site.id}/php-version`);
    const refusal = (version: string) => accepted.data?.refused.find((one) => one.version === version);
    const why = ({ version, lacks = [] }: (typeof others)[number]) => {
        const refused = refusal(version);
        if (refused) return `${refused.blocked_by ?? 'composer.json'} does not accept it`;
        return lacks.length > 0 ? `${site.server_name} has no ${formatChoice(lacks)} for it` : undefined;
    };
    const chosen = others.find((choice) => choice.version === form.data.version && !why(choice));
    const none = others.every((choice) => refusal(choice.version));

    function submit(event: FormEvent) {
        event.preventDefault();
        setErrors({});
        form.put(`/sites/${site.id}/php-version`, {
            preserveScroll: true,
            onStart: () => setBusy(true),
            onSuccess: close,
            onError: setErrors,
            onFinish: () => setBusy(false),
        });
    }

    return (
        <form noValidate onSubmit={submit} className="flex flex-col gap-4 text-[12.5px]">
            <VersionList
                legend="New version"
                autoFocus
                name="version"
                value={chosen?.version ?? null}
                onChange={(version) => {
                    setErrors({});
                    form.setData('version', version);
                }}
                options={others.map((choice) => ({
                    value: choice.version,
                    label: `PHP ${choice.version}`,
                    until: choice.until,
                    allUntil: choice.all_until,
                    badge: choice.state === 'suggested' || choice.state === 'new' ? choice.state : undefined,
                    refused: why(choice),
                }))}
            />
            <p role="status" className="-mt-2 min-h-4 text-[11.5px] leading-4 text-fg-muted">
                {accepted.loading
                    ? 'Reading which versions your app accepts…'
                    : accepted.error
                      ? 'Sokmo could not read which versions your app accepts. The check will show it.'
                      : none
                        ? 'Your app accepts no other version yet. Change composer.json or update the package, then deploy.'
                        : 'Read from composer.json and composer.lock of the live release.'}
            </p>
            <PhpSteps
                from={php.version}
                to={chosen?.version}
                installed={chosen?.installed}
                server={site.server_name ?? 'the server'}
                path={site.health_path}
            />
            <ul className="flex list-disc flex-col gap-1 pl-4 leading-relaxed text-fg-2 marker:text-fg-subtle">
                {extensions.length > 0 && (
                    <li>
                        {extensions.length > 1 ? 'Its extensions come' : 'Its extension comes'} along:{' '}
                        {formatList(extensions)}.
                    </li>
                )}
                {chosen?.state === 'new' && (
                    <li>Some extensions and packages may not support PHP {chosen.version} yet.</li>
                )}
                <li>Workers finish their job on the old version. Deploys wait until the change is done.</li>
            </ul>
            <FormAlert messages={[errors.version]} />
            <ActionBar cancel={close} busy={busy}>
                <Button type="submit" disabled={!chosen} loading={busy} loadingText="Starting">
                    {chosen ? `Change to PHP ${chosen.version}` : 'Choose a version'}
                </Button>
            </ActionBar>
        </form>
    );
}
