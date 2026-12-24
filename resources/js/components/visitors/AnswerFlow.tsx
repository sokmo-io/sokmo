import { useId, useRef, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { ChoiceBadge } from '@/components/ChoiceBadge';
import { control, ValidationMessage } from '@/components/Field';
import { Picker } from '@/components/Picker';
import { Pencil } from '@/components/icons';
import { quietLink } from '@/components/php/Rows';
import { cn } from '@/lib/cn';
import { logoSource, type AnswerDraft } from '@/lib/visitors';
import type { PublicId } from '@/types/models';
import type { VisitorChoice, VisitorQuestion, VisitorSite } from '@/types/pages';

import { AnswerPicture, SiteIcon, VisitorWindow } from './Pictures';
import { useWires } from './wires';

export const choices: { answer: VisitorChoice; name: string; about: string }[] = [
    { answer: 'page', name: 'Short page', about: 'Says there is no site' },
    { answer: 'site', name: 'A site', about: 'One of yours, you choose' },
    { answer: 'send', name: 'Send on', about: 'To another address' },
    { answer: 'nothing', name: 'No answer', about: 'Only a browser error' },
];

export interface AnswerFlowProps {
    question: VisitorQuestion;
    server: PublicId;
    /** What the visitor typed. */
    address: string;
    draft: AnswerDraft;
    sites: VisitorSite[];
    errors: Record<string, string>;
    onChange: (draft: AnswerDraft) => void;
    /** Opens the editor of the short page. Without it the page is the standard one. */
    onEdit?: () => void;
    /** Shows what is set, and lets nobody change it. */
    fixed?: boolean;
    className?: string;
}

/** What a visitor sees, and the four answers that it can come from. */
export function AnswerFlow({
    question,
    server,
    address,
    draft,
    sites,
    errors,
    onChange,
    onEdit,
    fixed = false,
    className,
}: AnswerFlowProps) {
    const around = useRef<HTMLDivElement>(null);
    const wires = useWires(around);
    const name = useId();
    const lit = choices.findIndex(({ answer }) => answer === draft.answer);
    return (
        <div
            ref={around}
            className={cn(
                'relative min-w-0 @min-[640px]:grid @min-[640px]:grid-cols-2 @min-[640px]:grid-rows-[auto_1fr] @min-[640px]:gap-x-9',
                '@min-[940px]:row-span-3 @min-[940px]:grid-cols-1 @min-[940px]:grid-rows-subgrid @min-[940px]:gap-x-0',
                className,
            )}
        >
            <svg
                aria-hidden="true"
                className="pointer-events-none absolute inset-0 size-full overflow-visible"
                fill="none"
            >
                {wires.map(
                    ({ d }, index) => index !== lit && <path key={index} d={d} stroke="var(--color-line-strong)" />,
                )}
                {wires[lit] && (
                    <>
                        <path d={wires[lit].d} stroke="var(--color-accent-fg)" strokeWidth={2} />
                        <circle cx={wires[lit].end[0]} cy={wires[lit].end[1]} r={4} fill="var(--color-accent-fg)" />
                    </>
                )}
            </svg>
            <div data-screen className="min-w-0 @min-[640px]:col-start-1 @min-[640px]:row-start-1">
                <VisitorWindow
                    className="h-[156px] @min-[640px]:h-[176px]"
                    seen={{
                        question,
                        address,
                        answer: draft.answer,
                        site: sites.find(({ id }) => id === draft.site),
                        to: draft.to,
                        page: draft.page,
                        logo: draft.page?.logo ? logoSource(server, draft.page.logo) : undefined,
                    }}
                />
            </div>
            <div
                role="radiogroup"
                aria-label="What visitors see"
                // A sheet opens on what is chosen. Without a choice, no answer may look like one.
                tabIndex={lit < 0 && !fixed ? -1 : undefined}
                data-autofocus={lit < 0 && !fixed ? true : undefined}
                className={cn(
                    'mt-3.5 ml-7 grid content-start gap-2 outline-none @min-[640px]:col-start-2 @min-[640px]:row-span-2 @min-[640px]:row-start-1 @min-[640px]:m-0',
                    '@min-[940px]:col-start-1 @min-[940px]:row-span-1 @min-[940px]:row-start-2 @min-[940px]:mt-8 @min-[940px]:grid-cols-4 @min-[940px]:content-stretch',
                )}
            >
                {choices.map((choice) => (
                    <Tile
                        key={choice.answer}
                        {...choice}
                        group={name}
                        chosen={choice.answer === draft.answer}
                        fixed={fixed}
                        onChoose={() => onChange({ ...draft, answer: choice.answer })}
                    />
                ))}
            </div>
            <div
                key={draft.answer}
                className="mt-3.5 min-w-0 motion-safe:animate-fade-in empty:hidden @min-[640px]:col-start-1 @min-[640px]:row-start-2 @min-[940px]:row-start-3"
            >
                <Detail {...{ draft, sites, errors, onChange, onEdit, fixed }} />
            </div>
        </div>
    );
}

function Tile({
    answer,
    name,
    about,
    group,
    chosen,
    fixed,
    onChoose,
}: (typeof choices)[number] & { group: string; chosen: boolean; fixed: boolean; onChoose: () => void }) {
    return (
        <label
            data-answer={answer}
            className={cn(
                'relative grid min-h-[62px] min-w-0 grid-cols-[68px_minmax(0,1fr)_auto] items-center gap-x-2 min-[380px]:grid-cols-[80px_minmax(0,1fr)_auto] min-[380px]:gap-x-3 overflow-hidden rounded-[10px] border pr-2 min-[380px]:pr-3',
                '@min-[640px]:grid-cols-[88px_minmax(0,1fr)_auto] @min-[640px]:gap-x-3.5',
                '@min-[940px]:block @min-[940px]:rounded-xl @min-[940px]:pr-0',
                'transition-[border-color,background-color] duration-[120ms] has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring)',
                chosen
                    ? 'border-accent-fg bg-accent-muted shadow-[inset_0_0_0_1px_var(--color-accent-fg)]'
                    : 'border-line bg-subtle',
                fixed ? !chosen && 'opacity-60' : cn('cursor-pointer', !chosen && 'hover:border-line-strong'),
            )}
        >
            <input
                type="radio"
                name={group}
                value={answer}
                checked={chosen}
                disabled={fixed}
                data-autofocus={chosen || undefined}
                onChange={onChoose}
                className="sr-only"
            />
            <span
                className={cn(
                    'grid h-full place-items-center border-r @min-[940px]:h-[100px] @min-[940px]:border-r-0 @min-[940px]:border-b',
                    chosen ? 'border-accent-line' : 'border-line',
                )}
            >
                <AnswerPicture answer={answer} className="h-10 w-[60px] @min-[940px]:h-12 @min-[940px]:w-[72px]" />
            </span>
            <span className="min-w-0 py-2 @min-[940px]:block @min-[940px]:px-[11px] @min-[940px]:pt-2.5 @min-[940px]:pb-3">
                <span className="block text-[14px] leading-5 font-semibold text-fg">{name}</span>
                <span className="block text-[12px] leading-4 text-fg-muted">{about}</span>
            </span>
            {answer === 'page' && (
                <ChoiceBadge
                    mark="suggested"
                    className="@min-[940px]:absolute @min-[940px]:top-[7px] @min-[940px]:right-[7px]"
                />
            )}
        </label>
    );
}

function Detail({
    draft,
    sites,
    errors,
    onChange,
    onEdit,
    fixed,
}: Pick<AnswerFlowProps, 'draft' | 'sites' | 'errors' | 'onChange' | 'onEdit' | 'fixed'>) {
    const id = useId();
    const error = (field: string) =>
        errors[field] && <ValidationMessage id={`${id}-${field}`}>{errors[field]}</ValidationMessage>;
    switch (draft.answer) {
        case null:
            return (
                <Says title="Nobody has chosen yet">
                    {fixed ? 'This is what the web server does by itself' : 'Choose what visitors see instead'}
                </Says>
            );
        case 'nothing':
            return <Says title="The connection closes">Nothing to set here</Says>;
        case 'page':
            return (
                <>
                    <Says
                        title={draft.page ? 'Your own page' : onEdit ? 'Own title, text and logo' : 'The standard page'}
                        action={
                            onEdit && (
                                <Button variant="default" icon={Pencil} onClick={onEdit}>
                                    Edit page
                                </Button>
                            )
                        }
                    >
                        {draft.page
                            ? draft.page.logo
                                ? 'With a logo, a title and a text'
                                : 'With a title and a text'
                            : onEdit
                              ? 'The standard page never says whose server it is'
                              : 'It never says whose server it is'}
                    </Says>
                    {error('title') || error('text') || error('logo')}
                </>
            );
        case 'site':
            return (
                <div className="grid gap-2">
                    {sites.length === 0 ? (
                        <Says title="There is no site to choose">It has to be on this server, and set up</Says>
                    ) : (
                        <Picker
                            label="Site"
                            value={draft.site}
                            placeholder="Choose a site"
                            searchPlaceholder="Find a site"
                            disabled={fixed}
                            invalid={Boolean(errors.site)}
                            describedBy={errors.site ? `${id}-site` : undefined}
                            options={sites.map((site) => ({
                                value: site.id,
                                label: site.name,
                                hint: site.domain,
                                icon: <SiteIcon site={site} />,
                            }))}
                            onChange={(site) => onChange({ ...draft, site })}
                        />
                    )}
                    {error('site')}
                    <p className="text-[12.5px] leading-[18px] text-pretty text-fg-muted">
                        Anybody can point a domain here, and your site then shows under their name.{' '}
                        {fixed ? (
                            'Send on'
                        ) : (
                            <button
                                type="button"
                                className={cn(quietLink, 'whitespace-nowrap')}
                                onClick={() => onChange({ ...draft, answer: 'send' })}
                            >
                                Send visitors on
                            </button>
                        )}{' '}
                        is safer: they land at your own address.
                    </p>
                </div>
            );
        case 'send': {
            const own = /^[a-z][a-z0-9+.-]*:\/\//i.test(draft.to);
            return (
                <div className="grid gap-2">
                    <div className="relative">
                        {!own && (
                            <span
                                aria-hidden="true"
                                className="pointer-events-none absolute inset-y-0 left-2.5 flex items-center text-base text-fg-muted sm:text-[12.5px]"
                            >
                                https://
                            </span>
                        )}
                        <input
                            type="text"
                            inputMode="url"
                            aria-label="Address that visitors are sent to"
                            aria-invalid={Boolean(errors.to)}
                            aria-describedby={cn(`${id}-about`, errors.to && `${id}-to`)}
                            className={cn(control, !own && 'pl-[66px] sm:pl-[54px]')}
                            placeholder="www.example.com"
                            autoCapitalize="none"
                            autoCorrect="off"
                            spellCheck={false}
                            maxLength={500}
                            disabled={fixed}
                            value={draft.to}
                            onChange={(event) =>
                                onChange({ ...draft, to: event.target.value.replace(/^\s*https:\/\//i, '') })
                            }
                        />
                    </div>
                    {error('to')}
                    <p id={`${id}-about`} className="text-[12.5px] leading-[18px] text-pretty text-fg-muted">
                        Visitors land there, and the address bar changes with them.
                    </p>
                </div>
            );
        }
    }
}

function Says({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
    return (
        <div className="flex items-center gap-3">
            <p className="min-w-0 flex-1">
                <span className="block text-[13px] leading-5 font-medium text-fg">{title}</span>
                <span className="block text-[12px] leading-4 text-fg-muted">{children}</span>
            </p>
            {action}
        </div>
    );
}
