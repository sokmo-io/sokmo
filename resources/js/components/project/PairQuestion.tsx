import { useForm } from '@inertiajs/react';
import { useId, useState, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { PartMark } from '@/components/icons/Chips';
import { Choice, Programs } from '@/components/server/Found';
import { foundName, foundTitle, inTheWay, portsOf, wouldStop } from '@/lib/foundPrograms';
import type { MakingServer } from '@/types/making';

import { CutName } from './ServerParts';

/** What ran on one of the two servers before Sokmo. Nothing is installed on it before somebody answers. */
export function PairQuestion({ server }: { server: MakingServer }) {
    const { programs = [], postgresql, keep } = server.question ?? {};
    const blocked = inTheWay(programs);
    const safer = blocked || wouldStop(programs);
    const [answer, setAnswer] = useState<'setup' | 'another'>(safer ? 'another' : 'setup');
    const [open, setOpen] = useState(true);
    const form = useForm({ seen: [] as string[], again: false, keep_open: true });
    const errors = form.errors as Record<string, string | undefined>;
    const title = useId();
    const group = useId();
    const old = programs.filter(({ kind }) => kind === 'database').map(foundName);
    // One old database is said in two sentences. Anything more is a list.
    const simple = programs.length === 1 && old.length === 1 && !blocked;
    const ruled = keep && answer === 'setup' && !blocked;
    const unknown = Boolean(ruled && open && !keep.known);

    function submit(event: FormEvent) {
        event.preventDefault();
        if (form.processing || unknown) return;
        const url = `/servers/${server.id}/found`;
        if (answer === 'another') return form.delete(url, { preserveScroll: true });
        form.transform(() => ({ seen: programs.map(({ name }) => name), again: blocked, keep_open: open }));
        form.post(url, { preserveScroll: true });
    }

    return (
        <form
            onSubmit={submit}
            aria-busy={form.processing}
            aria-labelledby={title}
            className="grid grid-cols-1 gap-3 px-4 pt-0.5 pb-4"
        >
            <div className="grid grid-cols-[16px_minmax(0,1fr)] gap-x-3">
                <span aria-hidden="true" className="grid h-5 place-items-center text-attention-fg">
                    <Icon name="alert" size={16} />
                </span>
                <h3
                    id={title}
                    className="text-[14px] leading-5 font-semibold text-balance text-fg [overflow-wrap:anywhere]"
                >
                    {foundTitle(programs)}
                </h3>
                <p className="col-start-2 mt-0.5 text-[12.5px] leading-[18px] text-pretty text-fg-2">
                    {simple
                        ? 'Sokmo did not install it, and does not touch it or its data.'
                        : `Sokmo did not install ${programs.length === 1 ? 'it' : 'them'}. Nothing on this server changes before you answer.`}
                </p>
            </div>
            {!simple && <Programs programs={programs} />}
            <fieldset className="@container grid grid-cols-1 gap-2">
                <legend className="sr-only">What should Sokmo do?</legend>
                <Choice
                    name={group}
                    checked={answer === 'setup'}
                    onChange={() => setAnswer('setup')}
                    suggested={!safer}
                    mark={
                        postgresql && !blocked ? (
                            <PartMark part="postgresql" size={24} />
                        ) : (
                            <Icon name={blocked ? 'refresh' : 'settings'} size={20} className="text-fg-2" />
                        )
                    }
                    title={blocked ? 'Check again' : postgresql ? `Add PostgreSQL ${postgresql}` : 'Set up this server'}
                >
                    {blocked
                        ? 'When it no longer runs on this server.'
                        : postgresql
                          ? `For your new sites. ${old[0] ?? 'The old one'} keeps running.`
                          : simple
                            ? `${old[0]} keeps running.`
                            : 'What runs there now changes as it says above.'}
                </Choice>
                <Choice
                    name={group}
                    checked={answer === 'another'}
                    onChange={() => setAnswer('another')}
                    suggested={safer}
                    mark={<Icon name="server" size={20} className="text-fg-2" />}
                    title="Use another server"
                >
                    This one stays as it is.
                </Choice>
            </fieldset>
            {ruled && (
                <label className="flex cursor-pointer items-start gap-2.5 border-t border-line-muted pt-3">
                    <input
                        type="checkbox"
                        checked={open}
                        onChange={(event) => setOpen(event.target.checked)}
                        className="mt-[2px] size-3.5 shrink-0 accent-accent-fg"
                    />
                    <span className="grid min-w-0 gap-0.5 text-[12.5px] leading-[18px]">
                        <span className="flex min-w-0 items-baseline gap-1 text-fg">
                            <span className="shrink-0">Keep {old.length === 1 ? old[0] : 'them'} open for</span>
                            <span title={keep.app} className="min-w-0 font-mono">
                                <CutName name={keep.app} />
                            </span>
                        </span>
                        <span className="text-[12px] leading-4 text-pretty text-fg-muted">
                            {open
                                ? `The new firewall closes ${portsOf(keep.ports)} for everybody else.`
                                : `The new firewall closes ${portsOf(keep.ports)} for everybody.`}
                        </span>
                    </span>
                </label>
            )}
            {unknown && (
                <p role="status" className="text-[12.5px] leading-[18px] text-pretty text-fg-2">
                    Sokmo does not know the address of {keep?.app} yet. Run its command first.
                </p>
            )}
            <FormAlert messages={[errors.server, errors.seen, errors.keep_open]} />
            <div className="flex justify-end">
                <Button type="submit" className="max-sm:w-full" loading={form.processing} disabled={unknown}>
                    {answer === 'another'
                        ? 'Use another server'
                        : blocked
                          ? 'Check again'
                          : postgresql
                            ? 'Set up with PostgreSQL'
                            : 'Set up this server'}
                </Button>
            </div>
        </form>
    );
}
