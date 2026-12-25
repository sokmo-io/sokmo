import { useForm } from '@inertiajs/react';
import { useId, useState, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { ChoiceBadge } from '@/components/ChoiceBadge';
import { FormAlert } from '@/components/FormAlert';
import { Alert } from '@/components/icons';
import { Icon } from '@/components/Icon';
import { PartMark, partName } from '@/components/icons/Chips';
import { cn } from '@/lib/cn';
import { foundName, foundTitle, inTheWay, whatHappens, wouldStop } from '@/lib/foundPrograms';
import type { FoundProgram, ServerDetail } from '@/types/models';

/**
 * What ran on the server before Sokmo, what a setup does to each of them, and the question: set it up, or
 * leave the machine as it is? Nothing is installed before somebody answers.
 */
export function FoundQuestion({ server }: { server: ServerDetail }) {
    const programs = server.found?.programs ?? [];
    const blocked = inTheWay(programs);
    const safer = blocked || wouldStop(programs);
    const [answer, setAnswer] = useState<'setup' | 'another'>(safer ? 'another' : 'setup');
    const form = useForm<{ seen: string[]; again: boolean }>({ seen: programs.map(({ name }) => name), again: false });
    const errors = form.errors as Record<string, string | undefined>;
    const title = useId();
    const group = useId();
    const adds = (server.programs ?? []).map(({ kind, version }) => `${partName(kind)} ${version}`);
    const database = server.role === 'database' && adds.length > 0;

    function submit(event: FormEvent) {
        event.preventDefault();
        if (form.processing) return;
        const url = `/servers/${server.id}/found`;
        if (answer === 'another') return form.delete(url);
        form.transform((data) => ({ ...data, seen: programs.map(({ name }) => name), again: blocked }));
        form.post(url, { preserveScroll: true });
    }

    return (
        <form onSubmit={submit} aria-busy={form.processing} aria-labelledby={title} className="grid gap-3.5">
            <div className="grid grid-cols-[24px_minmax(0,1fr)] gap-x-2">
                <span aria-hidden="true" className="grid h-5 place-items-center text-attention-fg">
                    <Alert size={18} />
                </span>
                <h2
                    id={title}
                    className="text-[14px] leading-5 font-semibold text-balance text-fg [overflow-wrap:anywhere]"
                >
                    {foundTitle(programs)}
                </h2>
                <p className="col-start-2 text-ui text-pretty text-fg-muted">
                    Sokmo did not install {programs.length === 1 ? 'it' : 'them'}. Nothing on this server changes before
                    you answer.
                </p>
            </div>
            <Programs programs={programs} />
            <fieldset>
                <legend className="sr-only">What should Sokmo do?</legend>
                <div className="@container grid grid-cols-1 gap-2">
                    <Choice
                        name={group}
                        checked={answer === 'setup'}
                        onChange={() => setAnswer('setup')}
                        suggested={!safer}
                        mark={
                            database && !blocked ? (
                                <PartMark part={server.programs?.[0]?.kind ?? 'postgresql'} size={26} />
                            ) : (
                                <Icon name={blocked ? 'refresh' : 'settings'} size={22} className="text-fg-2" />
                            )
                        }
                        title={blocked ? 'Check again' : database ? `Add ${adds.join(' and ')}` : 'Set up this server'}
                    >
                        {blocked
                            ? 'When it no longer runs on this server.'
                            : database
                              ? 'For your new sites. The rest happens as it says above.'
                              : 'What runs there now changes as it says above.'}
                    </Choice>
                    <Choice
                        name={group}
                        checked={answer === 'another'}
                        onChange={() => setAnswer('another')}
                        suggested={safer}
                        mark={<Icon name="server" size={22} className="text-fg-2" />}
                        title="Use another server"
                    >
                        This one stays as it is, and leaves Sokmo.
                    </Choice>
                </div>
            </fieldset>
            <FormAlert messages={[errors.server, errors.seen]} />
            <ActionBar>
                <Button type="submit" variant="primary" loading={form.processing}>
                    {answer === 'another' ? 'Use another server' : blocked ? 'Check again' : 'Set up this server'}
                </Button>
            </ActionBar>
        </form>
    );
}

/** The same answer for a server whose command stopped at such a program. */
export function AnotherServer({ server }: { server: { id: string } }) {
    const form = useForm({});
    return (
        <Button variant="default" loading={form.processing} onClick={() => form.delete(`/servers/${server.id}/found`)}>
            Use another server
        </Button>
    );
}

export function Programs({ programs }: { programs: FoundProgram[] }) {
    const closes = programs.some(({ effect }) => effect === 'closed');
    return (
        <div className="rounded-lg border border-line bg-subtle">
            <ul className="divide-y divide-line">
                {programs.map((program) => (
                    <li key={program.name} className="grid grid-cols-[24px_minmax(0,1fr)] gap-x-2.5 px-3 py-2.5">
                        <span aria-hidden="true" className="grid h-[18px] place-items-center text-fg-2">
                            {program.kind === 'other' || program.name === 'apache2' ? (
                                <Icon name={program.kind === 'web' ? 'site' : 'terminal'} size={16} />
                            ) : (
                                <PartMark part={program.name} size={16} />
                            )}
                        </span>
                        <span className="flex min-w-0 items-start justify-between gap-2 text-[13px] leading-[18px] font-medium text-fg">
                            <span className="min-w-0 [overflow-wrap:anywhere]">{foundName(program)}</span>
                            {program.new && <ChoiceBadge mark="new" />}
                        </span>
                        <span className="col-start-2 text-[12.5px] leading-[18px] text-pretty text-fg-muted">
                            {whatHappens(program)}
                        </span>
                    </li>
                ))}
            </ul>
            {closes && (
                <p className="border-t border-line px-3 py-2.5 text-[12px] leading-4 text-pretty text-fg-muted">
                    Ports that you opened yourself with ufw stay open.
                </p>
            )}
        </div>
    );
}

export function Choice({
    mark,
    title,
    suggested,
    children,
    ...input
}: {
    name: string;
    checked: boolean;
    onChange: () => void;
    mark: ReactNode;
    title: ReactNode;
    suggested: boolean;
    children: ReactNode;
}) {
    return (
        <label
            className={cn(
                'ui-lift grid min-h-14 cursor-pointer grid-cols-[32px_minmax(0,1fr)_auto] items-center gap-x-3 rounded-lg border border-line bg-subtle px-3 py-2.5',
                'hover:border-line-strong has-checked:border-accent-line has-checked:bg-accent-muted @min-[22rem]:grid-cols-[32px_minmax(0,1fr)_auto_auto]',
                'has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring)',
            )}
        >
            <span aria-hidden="true" className="grid place-items-center @max-[22rem]:row-span-2">
                {mark}
            </span>
            <span className="grid min-w-0">
                <span className="text-ui font-medium text-fg [overflow-wrap:anywhere]">{title}</span>
                <span className="text-[12px] leading-4 text-pretty text-fg-muted [overflow-wrap:anywhere]">
                    {children}
                </span>
            </span>
            {suggested && (
                <ChoiceBadge
                    mark="suggested"
                    className="@max-[22rem]:col-start-2 @max-[22rem]:row-start-2 @max-[22rem]:mt-1.5 @max-[22rem]:justify-self-start"
                />
            )}
            <input
                type="radio"
                {...input}
                className="col-start-3 row-start-1 size-3.5 accent-accent-fg focus-visible:outline-none @max-[22rem]:row-span-2 @min-[22rem]:col-start-4"
            />
        </label>
    );
}
