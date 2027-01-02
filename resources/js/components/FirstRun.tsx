import { router, usePage } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import { buildStep, midSentence, stepCopy, stepFirst, whoCan } from '@/lib/firstRun';
import { dismissToast, visitToast } from '@/lib/toasts';
import type { PublicId } from '@/types/models';
import type { FirstRun, FirstRunKey, FirstRunStep, Project } from '@/types/shared';

import { Banner } from './Banner';
import { Button, type ButtonSize, type ButtonVariant } from './Button';
import { Card, CardHeader } from './Card';
import { previewDeploy } from './deploy/DeployDialog';
import { EmptyState, EmptyStateAction } from './EmptyState';
import { GuideLink } from './GuideLink';
import type { ArtName } from './illustrations';
import { StepIcon } from './Steps';

/** The checklist's data while the team has nothing live, whether or not the person hid it. */
export function useFirstRun(): FirstRun | null {
    return usePage().props.first_run ?? null;
}

function setHidden(hidden: boolean, options: Parameters<typeof router.put>[2] = {}) {
    router.put('/first-run', { hidden }, { preserveScroll: true, ...options });
}

function hide() {
    const toast = visitToast({
        loading: 'Hiding the checklist…',
        failed: 'Couldn’t hide the checklist. Try again.',
        action: {
            label: 'Undo',
            onSelect: (id) => {
                dismissToast(id);
                setHidden(false);
            },
        },
    });
    setHidden(true, {
        ...toast,
        // The button that had focus is gone.
        onSuccess: () => document.getElementById('main')?.focus({ preventScroll: true }),
    });
}

/** What a step's button does, or null when the person can do nothing about it. */
export function stepAction(step: FirstRunStep): { href: string } | { onClick: () => void } | null {
    const { key, state, id, href, allowed } = step;
    if (state === 'blocked' || (state === 'todo' && !allowed)) return null;
    if (key === 'deploy' && state === 'todo' && id) return { onClick: () => previewDeploy(id) };
    return href ? { href } : null;
}

export function StepButton({
    step,
    run,
    variant,
    size,
}: {
    step: FirstRunStep;
    run: FirstRun;
    variant: ButtonVariant;
    size: ButtonSize;
}) {
    const { label, action: text } = stepCopy(step, run);
    const action = stepAction(step);
    if (!action || !text) return null;
    return (
        <Button {...action} variant={variant} size={size}>
            {text}
            {!text.includes(label) && <span className="sr-only">: {label}</span>}
        </Button>
    );
}

const spoken = { todo: 'to do', blocked: 'not yet', running: 'in progress', failed: 'failed', done: 'done' };

function Mark({ step, number, next }: { step: FirstRunStep; number?: number; next: boolean }) {
    const icon = { done: 'ok', running: 'running', failed: 'failed' } as const;
    return (
        <span
            aria-hidden="true"
            className={cn(
                'nums grid size-[22px] shrink-0 place-items-center rounded-full border text-[11px] font-medium',
                step.state === 'done'
                    ? 'border-transparent bg-success-muted'
                    : step.state === 'failed'
                      ? 'border-transparent bg-danger-muted'
                      : step.state === 'running'
                        ? 'border-transparent bg-info-muted'
                        : next
                          ? 'border-accent-line bg-accent-muted text-accent-fg'
                          : 'border-line-strong text-fg-subtle',
            )}
        >
            {step.state === 'todo' || step.state === 'blocked' ? (
                number
            ) : (
                <StepIcon state={icon[step.state]} size={12} />
            )}
        </span>
    );
}

function StepText({ step, run, children }: { step: FirstRunStep; run: FirstRun; children?: ReactNode }) {
    const { label, detail } = stepCopy(step, run);
    return (
        <span className="flex min-w-0 flex-col gap-0.5 [overflow-wrap:anywhere]">
            <span className={cn('text-[13px] font-medium', step.state === 'done' ? 'text-fg-muted' : 'text-fg')}>
                {label}
                <span className="sr-only">, {spoken[step.state]}</span>
            </span>
            <span className={cn('text-[12px] text-pretty', step.state === 'failed' ? 'text-fg-2' : 'text-fg-muted')}>
                {detail}
                {children}
            </span>
        </span>
    );
}

/**
 * Until a deploy is live: the five steps to get there, each with its state from the team's own
 * records. Only the next one has the main button.
 */
export function FirstRunChecklist({ run }: { run: FirstRun }) {
    const steps = run.steps.filter((step) => !step.optional);
    const optional = run.steps.filter((step) => step.optional);
    const done = steps.filter((step) => step.state === 'done').length;

    return (
        <div
            className={cn(
                'grid grid-cols-1 items-start gap-3.5',
                optional.length > 0 && 'xl:grid-cols-[minmax(0,1fr)_344px]',
            )}
        >
            <Card as="section" aria-labelledby="first-run-title">
                <CardHeader
                    id="first-run-title"
                    title="Get to your first live deploy"
                    icon="rocket"
                    description={`${done} of ${steps.length} done`}
                    actions={
                        <Button size="sm" variant="invisible" className="-my-1" onClick={hide}>
                            Hide<span className="sr-only"> this checklist</span>
                        </Button>
                    }
                />
                <ol className="flex flex-col px-4 pb-1">
                    {steps.map((step, index) => {
                        const next = step.key === run.next;
                        return (
                            <li
                                key={step.key}
                                aria-current={next ? 'step' : undefined}
                                className="row-rule grid min-h-[68px] grid-cols-[22px_minmax(0,1fr)] items-start gap-x-3 gap-y-2.5 py-3.5 [--rule-inset:0px] sm:grid-cols-[22px_minmax(0,1fr)_auto] sm:items-center"
                            >
                                <Mark step={step} number={index + 1} next={next} />
                                <StepText step={step} run={run}>
                                    {!step.allowed &&
                                        (step.state === 'todo' || step.state === 'failed') &&
                                        ` Ask ${whoCan(run.managers)}.`}
                                </StepText>
                                {step.state !== 'done' && (
                                    <span className="col-start-2 empty:hidden sm:col-start-3">
                                        <StepButton
                                            step={step}
                                            run={run}
                                            variant={next && step.allowed ? 'primary' : 'default'}
                                            size={next && step.allowed ? 'md' : 'sm'}
                                        />
                                    </span>
                                )}
                            </li>
                        );
                    })}
                </ol>
                <GuideLink to="first-site" className="mx-4 mb-4" />
            </Card>
            {optional.length > 0 && (
                <Card as="section" aria-labelledby="first-run-optional-title">
                    <CardHeader id="first-run-optional-title" title="Good to have" icon="bell" description="Optional" />
                    <ul className="flex flex-col px-4 pb-1">
                        {optional.map((step) => (
                            <li
                                key={step.key}
                                className="row-rule flex flex-col items-start gap-2.5 py-3.5 [--rule-inset:0px]"
                            >
                                <span className="flex items-start gap-3">
                                    {step.state === 'done' && <Mark step={step} next={false} />}
                                    <StepText step={step} run={run} />
                                </span>
                                {step.state !== 'done' && (
                                    <StepButton step={step} run={run} variant="default" size="sm" />
                                )}
                            </li>
                        ))}
                    </ul>
                </Card>
            )}
        </div>
    );
}

/** An empty page during the first run: what the page is for, then the step that comes first. */
export function FirstRunEmpty({
    run,
    art,
    own,
    title,
    children,
}: {
    run: FirstRun;
    art: ArtName;
    /** The step this page is about, so it does not come "first". */
    own?: FirstRunKey;
    title: string;
    children: ReactNode;
}) {
    const step = buildStep(run);
    const action = step && stepAction(step);
    const copy = step && stepCopy(step, run);
    return (
        <EmptyState
            art={art}
            title={title}
            guide={step?.allowed && 'first-site'}
            action={action && copy?.action && <EmptyStateAction {...action}>{copy.action}</EmptyStateAction>}
        >
            {children} {step && (step.key === own ? copy?.detail : stepFirst(step, run))}
            {step && !step.allowed && step.state !== 'running' && ` Ask ${whoCan(run.managers)}.`}
        </EmptyState>
    );
}

/** No sites to list: the step that comes before one, or the way to add one. */
export function SitesEmpty({ project }: { project?: Project | null }) {
    const { manage } = usePermissions();
    const run = useFirstRun();
    const title = project ? `No sites in ${project.name}` : 'No sites yet';
    if (run)
        return (
            <FirstRunEmpty run={run} art="sites" own="site" title={title}>
                A site is an app from GitHub on a server of yours.
            </FirstRunEmpty>
        );
    return (
        <EmptyState
            art="sites"
            title={title}
            guide={manage && 'create-site'}
            action={
                manage && (
                    <EmptyStateAction href={'/sites/create' + (project ? `?project=${project.id}` : '')}>
                        Create a site
                    </EmptyStateAction>
                )
            }
        >
            {manage
                ? 'Connect a GitHub repository and domain to a ready server.'
                : 'Ask an owner or admin to add a site.'}
        </EmptyState>
    );
}

const finished: Partial<Record<FirstRunKey, string>> = {
    security: 'Your sign-in has a second factor.',
    github: 'GitHub is connected.',
    notifications: 'You added a channel.',
    storage: 'Storage is connected.',
};

/** The card below, for a page that moves the focus there. */
export const NEXT_STEP = 'next-step';

/** On the page of a step that is done, or that goes on without you: where to go next. */
export function NextStep({ after, id }: { after: FirstRunKey; id?: PublicId }) {
    const run = useFirstRun();
    const current = run?.steps.find((step) => step.key === after && (!id || step.id === id));
    const next = run?.steps.find((step) => step.key === run.next);
    if (!run || run.hidden || !current || !next?.allowed || next.key === after) return null;
    if (current.state !== 'done' && current.state !== 'running') return null;
    return (
        <div
            id={NEXT_STEP}
            role="group"
            tabIndex={-1}
            aria-labelledby={`${NEXT_STEP}-title ${NEXT_STEP}-text`}
            className="rounded-lg"
        >
            <Banner
                tone={current.state === 'done' ? 'ok' : 'info'}
                title={
                    <span id={`${NEXT_STEP}-title`}>
                        {current.state === 'done' ? finished[after] : 'This goes on without you.'}
                    </span>
                }
                actions={<StepButton step={next} run={run} variant="default" size="sm" />}
            >
                <span id={`${NEXT_STEP}-text`} className="text-fg-2">
                    Next: {midSentence(next, stepCopy(next, run).detail)}
                </span>
            </Banner>
        </div>
    );
}

/** In Help: brings back a hidden checklist. */
export function ShowFirstRun({ onShown, className }: { onShown?: () => void; className?: string }) {
    const run = useFirstRun();
    const [busy, setBusy] = useState(false);
    if (!run?.hidden) return null;
    return (
        <div className={cn('flex items-center justify-between gap-3', className)}>
            <span className="min-w-0 text-[12.5px] text-fg-2">The first deploy checklist is hidden.</span>
            <Button
                size="sm"
                variant="default"
                loading={busy}
                onClick={() =>
                    setHidden(false, {
                        onStart: () => setBusy(true),
                        onFinish: () => setBusy(false),
                        onSuccess: () => {
                            onShown?.();
                            router.visit('/');
                        },
                    })
                }
            >
                Show it
            </Button>
        </div>
    );
}
