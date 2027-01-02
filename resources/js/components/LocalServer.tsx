import { Link, useForm } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card, CardBody, CardHeader } from '@/components/Card';
import { ChoiceBadge } from '@/components/ChoiceBadge';
import { FormAlert } from '@/components/FormAlert';
import { StepChecklist } from '@/components/Steps';
import { Check, ChevronRight } from '@/components/icons';
import { Icon } from '@/components/Icon';
import { IconTile } from '@/components/Tile';
import { useQueryParam } from '@/hooks/useQueryParam';
import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import type { ProvisionStep } from '@/types/models';
import type { LocalServerChoice } from '@/types/pages';

/** A server that is sold with 2 GB says a little less. */
const isSmall = (mib: number | null) => mib !== null && mib < 1900;

/** The size that it was bought as, and what to expect of it. */
function about(mib: number | null, otherwise: string) {
    if (mib === null) return otherwise;
    const size = `${Math.round(mib / 1024)} GB of memory`;
    return isSmall(mib) ? `${size}, enough for a small website. We suggest 2 GB.` : `${size}. ${otherwise}`;
}

/** What comes after the start: this page again, the first site, or without one the page of the server. */
type Next = 'here' | 'site';

function useStart(next?: Next) {
    const project = useQueryParam('project');
    // Only "site" leaves the address behind. The other two keep it or need no project.
    const form = useForm({ next, ...(next === 'site' && project && { project }) });
    return {
        busy: form.processing,
        // The question is answered, so the way back does not ask it again.
        start: () => form.post('/servers/local', { replace: next === 'site' }),
        errors: <FormAlert messages={Object.values<string>(form.errors)} className="col-span-full" />,
    };
}

/** For somebody who adds a server while the one of the panel is still free. */
export function OnThisServer({ server: { refusal, memory_mib } }: { server: LocalServerChoice }) {
    const { busy, start, errors } = useStart();
    return (
        <>
            <button
                type="button"
                className="ui-lift flex min-w-0 items-center gap-3 rounded-xl border border-line bg-subtle p-3 text-left hover:border-line-strong disabled:cursor-not-allowed disabled:hover:border-line"
                disabled={Boolean(refusal) || busy}
                onClick={start}
            >
                <IconTile icon="sokmo" />
                <span className="grid min-w-0 flex-1 text-xs leading-5 text-fg-muted">
                    <span className="text-ui font-medium text-fg">Same server as Sokmo</span>
                    {refusal ?? about(memory_mib, 'Your sites run beside the panel.')}
                </span>
                {!refusal && <ChevronRight size={16} aria-hidden="true" className="shrink-0 text-fg-muted" />}
            </button>
            {errors}
        </>
    );
}

const WAY = ['Server', 'Code', 'Live'];

/** Where a person is on the way to a first site. */
export function FirstSiteWay({ at }: { at: number }) {
    return (
        <ol aria-label="Steps to your first site" className="flex items-center gap-2.5 text-ui text-fg-muted">
            {WAY.map((word, index) => (
                <li
                    key={word}
                    aria-current={index === at ? 'step' : undefined}
                    className={cn('flex items-center gap-2.5', index === at && 'font-medium text-fg')}
                >
                    {index > 0 && <span aria-hidden="true" className="h-px w-5 bg-line-strong sm:w-10" />}
                    <span
                        className={cn(
                            'grid size-6 place-items-center rounded-full border text-xs',
                            index === at ? 'border-accent-fg bg-accent-muted text-accent-fg' : 'border-line',
                        )}
                    >
                        {index < at ? (
                            <>
                                <Check className="size-3.5 text-success-fg" />
                                <span className="sr-only">Done:</span>
                            </>
                        ) : (
                            index + 1
                        )}
                    </span>
                    {word}
                </li>
            ))}
        </ol>
    );
}

function Part({ icon, word }: { icon: 'sokmo' | 'site'; word: string }) {
    return (
        <span className="grid h-[58px] w-[74px] content-center justify-items-center gap-1 rounded-lg border border-line-strong bg-raised text-[12px] leading-4 text-fg sm:w-21">
            <Icon name={icon} size={20} className="text-accent-fg" />
            {word}
        </span>
    );
}

function Machine({ name, children }: { name: string; children: ReactNode }) {
    return (
        <span className="grid justify-items-center gap-1.5 text-[12px] leading-4 text-fg-muted">
            <span className="flex gap-2 rounded-xl border border-dashed border-line-strong bg-inset p-2">
                {children}
            </span>
            {name}
        </span>
    );
}

const place =
    'ui-lift grid w-full overflow-hidden rounded-xl border border-line bg-subtle text-left hover:border-line-strong disabled:cursor-not-allowed disabled:hover:border-line';
const scene = 'flex h-[132px] items-center justify-center gap-3 border-b border-line bg-sunken sm:h-[150px] sm:gap-5';

function Choice({ title, text, suggested }: { title: string; text: string; suggested?: boolean }) {
    return (
        <span className="grid gap-0.5 px-4 py-3">
            <span className="flex min-h-6 items-center justify-between gap-3 text-[15px] font-semibold text-fg">
                {title}
                {suggested && <ChoiceBadge mark="suggested" />}
            </span>
            <span className="text-ui text-fg-muted">{text}</span>
        </span>
    );
}

export function WhereSitesRun({ server: { refusal, memory_mib }, next }: { server: LocalServerChoice; next: Next }) {
    const project = useQueryParam('project');
    const { busy, start, errors } = useStart(next);
    return (
        <section aria-labelledby="where-sites-run" className="grid gap-5">
            <div className="grid gap-1">
                <h2 id="where-sites-run" className="text-[20px] leading-7 font-semibold text-balance text-fg">
                    Where should your website run?
                </h2>
                <p className="text-ui text-pretty text-fg-muted">You can add more servers later.</p>
            </div>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 sm:gap-3.5">
                <button type="button" className={place} disabled={Boolean(refusal) || busy} onClick={start}>
                    <span aria-hidden="true" className={scene}>
                        <Machine name="This server">
                            <Part icon="sokmo" word="Sokmo" />
                            <Part icon="site" word="Website" />
                        </Machine>
                    </span>
                    <Choice
                        title="Same server as Sokmo"
                        text={
                            refusal ??
                            (isSmall(memory_mib) ? about(memory_mib, '') : 'Nothing to buy. Ready in about a minute.')
                        }
                        suggested={!refusal && !isSmall(memory_mib)}
                    />
                </button>
                <Link
                    href={`/servers/create?${new URLSearchParams({ different: '1', ...(project && { project }) })}`}
                    className={place}
                >
                    <span aria-hidden="true" className={scene}>
                        <Machine name="This server">
                            <Part icon="sokmo" word="Sokmo" />
                        </Machine>
                        <span className="mb-5 h-0.5 w-5 bg-accent-fg sm:w-12" />
                        <Machine name="Another server">
                            <Part icon="site" word="Website" />
                        </Machine>
                    </span>
                    <Choice title="A different server" text="Use one you have, or create one." />
                </Link>
                {errors}
            </div>
        </section>
    );
}

export function PreparingServer({
    id,
    steps,
    failed,
    error,
}: {
    id: string;
    steps: ProvisionStep[];
    failed: boolean;
    error?: string | null;
}) {
    const form = useForm({});
    const { role } = usePermissions();
    return (
        <Card aria-live="polite">
            <CardHeader title="Preparing this server" icon="server">
                {!failed && <span className="text-xs text-fg-muted">Takes about a minute</span>}
            </CardHeader>
            <StepChecklist
                items={steps.map(({ position, label, status }) => ({ key: position, label, state: status }))}
            />
            {failed && (
                <CardBody className="grid justify-items-start gap-3 pt-3">
                    <FormAlert
                        title="Setup stopped"
                        messages={[error ?? 'Check this server and try again.', ...Object.values<string>(form.errors)]}
                    />
                    {role === 'owner' ? (
                        <Button
                            variant="primary"
                            loading={form.processing}
                            onClick={() => form.post(`/servers/${id}/provision`, { preserveScroll: true })}
                        >
                            Retry
                        </Button>
                    ) : (
                        <p className="text-xs text-fg-muted">Ask an owner to retry setup.</p>
                    )}
                </CardBody>
            )}
        </Card>
    );
}
