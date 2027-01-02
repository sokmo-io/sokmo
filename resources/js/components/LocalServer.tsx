import { Link, useForm } from '@inertiajs/react';

import { Button } from '@/components/Button';
import { Card, CardBody, CardHeader } from '@/components/Card';
import { ChoiceBadge } from '@/components/ChoiceBadge';
import { FormAlert } from '@/components/FormAlert';
import { StepChecklist } from '@/components/Steps';
import { ChevronRight } from '@/components/icons';
import { Box, Picture, pictureCard, Words } from '@/components/ServerPlan';
import { IconTile } from '@/components/Tile';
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
    return isSmall(mib) ? `${size}, enough for a small app. We suggest 2 GB.` : `${size}. ${otherwise}`;
}

/** `back`: to the page that asked, where the new site goes on. Otherwise to the page of the server. */
function useStart(back: boolean) {
    const form = useForm({ back });
    return {
        busy: form.processing,
        start: () => form.post('/servers/local'),
        errors: <FormAlert messages={Object.values<string>(form.errors)} className="col-span-full" />,
    };
}

/** For somebody who adds a server while the one of the panel is still free. */
export function OnThisServer({ server: { refusal, memory_mib } }: { server: LocalServerChoice }) {
    const { busy, start, errors } = useStart(false);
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
                    <span className="text-ui font-medium text-fg">On this server</span>
                    {refusal ?? about(memory_mib, 'Your sites run beside the panel.')}
                </span>
                {!refusal && <ChevronRight size={16} aria-hidden="true" className="shrink-0 text-fg-muted" />}
            </button>
            {errors}
        </>
    );
}

const panel = <Box icon="sokmo" word="Panel" className="text-accent-fg" />;
const sites = <Box icon="site" word="Sites" className="text-accent-fg" />;

export function WhereSitesRun({ server: { refusal, memory_mib } }: { server: LocalServerChoice }) {
    const { busy, start, errors } = useStart(true);
    return (
        <section aria-labelledby="where-sites-run" className="grid gap-3.5">
            <h2 id="where-sites-run" className="text-[15px] font-semibold text-fg">
                Where do your sites run?
            </h2>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 sm:gap-3.5">
                <button
                    type="button"
                    className={cn(pictureCard, 'text-left disabled:cursor-not-allowed disabled:hover:border-line')}
                    disabled={Boolean(refusal) || busy}
                    onClick={start}
                >
                    <Picture parts={[panel, sites]} />
                    <Words
                        title="On this server"
                        text={refusal ?? about(memory_mib, 'Nothing else to buy.')}
                        after={!refusal && !isSmall(memory_mib) && <ChoiceBadge mark="suggested" />}
                    />
                </button>
                <Link href="/servers/create" className={pictureCard}>
                    <Picture two parts={[panel, sites]} />
                    <Words title="On other servers" text="Connect one you own, or create a new one." />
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
