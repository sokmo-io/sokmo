import { router } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Banner, FormAlert } from '@/components/FormAlert';
import { ChevronRight, Clock, Eye } from '@/components/icons';
import { StatusMark } from '@/components/StatusLed';
import { useRoomy } from '@/hooks/useWide';
import { plural } from '@/lib/format';
import { tabHref } from '@/lib/serverParts';
import {
    asDraft,
    asWish,
    both,
    errorsOf,
    isChanged,
    isWhole,
    otherQuestion,
    questions,
    type AnswerDraft,
} from '@/lib/visitors';
import type { ServerDetail } from '@/types/models';
import type { OwnPage, ServerVisitors, VisitorQuestion } from '@/types/pages';

import { AnswerFlow } from './AnswerFlow';
import { PageEditor } from './PageEditor';
import { AnswerPicture } from './Pictures';

type Drafts = Partial<Record<VisitorQuestion, AnswerDraft>>;

const INTRO = 'What comes out when an address leads here, but not to a site';

export const visitorAddress = (server: { ip_address: string | null }, question: VisitorQuestion): string => {
    if (question === 'domain') return 'store.example.com';
    const ip = server.ip_address ?? '203.0.113.10';
    return ip.includes(':') ? `[${ip}]` : ip;
};

/** What visitors get who come to this server and to none of its sites. */
export function VisitorsCard({
    server,
    visitors,
    manage: mayManage,
}: {
    server: ServerDetail;
    visitors: ServerVisitors;
    manage: boolean;
}) {
    const manage = mayManage && !visitors.refusal;
    const roomy = useRoomy();
    const [drafts, setDrafts] = useState<Drafts>({});
    const [errors, setErrors] = useState<Record<string, string>>({});
    const [saving, setSaving] = useState(false);
    const [sheet, setSheet] = useState<VisitorQuestion | null>(null);
    const [editing, setEditing] = useState<VisitorQuestion | null>(null);

    const draftOf = (question: VisitorQuestion) => drafts[question] ?? asDraft(visitors[question]);
    const changed = both.filter((question) => isChanged(draftOf(question), visitors[question]));
    const change = (question: VisitorQuestion, draft: AnswerDraft) => {
        setDrafts((last) => ({ ...last, [question]: draft }));
        setErrors({});
    };
    const forget = (given: VisitorQuestion[]) => {
        setDrafts((last) =>
            Object.fromEntries(Object.entries(last).filter(([key]) => !given.includes(key as VisitorQuestion))),
        );
        setErrors({});
    };

    function save(answers: Drafts, done?: () => void) {
        const given = both.filter((question) => answers[question]);
        router.put(
            `/servers/${server.id}/visitors`,
            Object.fromEntries(given.map((question) => [question, asWish(answers[question]!)])) as never,
            {
                preserveScroll: true,
                preserveState: true,
                onStart: () => {
                    setSaving(true);
                    setErrors({});
                },
                onSuccess: () => {
                    forget(given);
                    done?.();
                },
                onError: setErrors,
                onFinish: () => setSaving(false),
            },
        );
    }

    function savePage(question: VisitorQuestion, page: OwnPage | null, same: boolean) {
        const other = otherQuestion(question);
        save(
            {
                [question]: { ...draftOf(question), answer: 'page', page },
                ...(same && { [other]: { ...draftOf(other), answer: 'page', page } }),
            },
            () => {
                setEditing(null);
                setSheet(null);
            },
        );
    }

    /** Both show the same words, or both show their standard page. */
    function sharesPage(question: VisitorQuestion): boolean {
        const [mine, theirs] = [draftOf(question), draftOf(otherQuestion(question))];
        return theirs.answer === 'page' && JSON.stringify(mine.page) === JSON.stringify(theirs.page);
    }

    const flow = (question: VisitorQuestion) =>
        visitors[question]?.answer === 'unknown' ? (
            <p className="text-ui text-fg-muted">Unknown</p>
        ) : (
            <AnswerFlow
                question={question}
                server={server.id}
                address={visitorAddress(server, question)}
                draft={draftOf(question)}
                sites={visitors.sites}
                errors={errorsOf(errors, question)}
                onChange={(draft) => change(question, draft)}
                onEdit={manage ? () => setEditing(question) : undefined}
                fixed={!manage}
            />
        );
    const header = (
        <CardHeader id="visitors-title" title="Visitors without a site" icon="domain" description={roomy && INTRO} />
    );

    const old = server.ssh_user !== 'sokmo';
    if (old || visitors.agent_needed) {
        return (
            <Card as="section" id="visitors" aria-labelledby="visitors-title" className="scroll-mt-24">
                {header}
                <div className="flex items-center gap-4 border-t border-line p-4 pt-3">
                    <AnswerPicture answer="page" className="h-10 w-[60px] opacity-60" />
                    <p className="min-w-0 flex-1 text-[13px] leading-5 text-pretty text-fg-muted">
                        <span className="block font-medium text-fg">
                            {old ? 'This needs the Sokmo agent' : `This needs sokmo-agent ${visitors.agent_needed}`}
                        </span>
                        {old
                            ? 'Sokmo still signs in to this server as root.'
                            : `This server has ${server.agent_version}. Sokmo updates it by itself within a day.`}{' '}
                        Until then visitors get what they get today.
                    </p>
                    {old && manage && (
                        <Button variant="default" href={tabHref(server.id, 'access')} className="max-sm:hidden">
                            Switch to the agent
                        </Button>
                    )}
                </div>
            </Card>
        );
    }

    return (
        <Card as="section" id="visitors" aria-labelledby="visitors-title" className="scroll-mt-24">
            {header}
            {visitors.refusal && <Banner tone="info" title={visitors.refusal} className="mx-4 mb-3" />}
            {roomy ? (
                <div className="@container border-t border-line">
                    <div className="@min-[940px]:grid @min-[940px]:grid-cols-2 @min-[940px]:grid-rows-[repeat(4,auto)]">
                        {both.map((question) => (
                            <section
                                key={question}
                                aria-label={questions[question].ask}
                                className="px-4 pt-3.5 pb-4 not-first:border-t not-first:border-line @min-[940px]:row-span-4 @min-[940px]:grid @min-[940px]:grid-rows-subgrid @min-[940px]:not-first:border-t-0 @min-[940px]:not-first:border-l"
                            >
                                <div className="mb-3 flex items-end gap-3">
                                    <div className="min-w-0 flex-1">
                                        <h3 className="text-answer text-fg">{questions[question].ask}</h3>
                                        <p className="text-[12px] leading-4 text-fg-muted">
                                            {questions[question].about}
                                        </p>
                                    </div>
                                    <When
                                        blocked={Boolean(visitors.refusal)}
                                        waiting={visitors[question]?.waiting ?? false}
                                        changed={changed.includes(question)}
                                    />
                                </div>
                                {flow(question)}
                            </section>
                        ))}
                    </div>
                </div>
            ) : (
                <ul className="border-t border-line">
                    {both.map((question) => (
                        <li key={question} className="border-line-muted not-first:border-t">
                            <Row
                                question={question}
                                draft={asDraft(visitors[question])}
                                visitors={visitors}
                                onOpen={() => setSheet(question)}
                            />
                        </li>
                    ))}
                </ul>
            )}
            {roomy && errors.visitors && !editing && (
                <div className="px-4 pb-4">
                    <FormAlert messages={[errors.visitors]} />
                </div>
            )}
            {roomy && changed.length > 0 && (
                <div
                    role="region"
                    aria-label="Answers that are not saved"
                    className="flex flex-wrap items-center gap-3 border-t border-line px-4 py-3"
                >
                    <p className="flex min-w-0 flex-1 items-center gap-2 text-[13px] leading-5 font-medium text-fg">
                        <StatusMark tone="neutral" />
                        {plural(changed.length, 'answer')} not saved
                    </p>
                    <Button variant="invisible" disabled={saving} onClick={() => forget(both)}>
                        Discard
                    </Button>
                    <Button
                        variant="primary"
                        disabled={!changed.every((question) => isWhole(draftOf(question)))}
                        loading={saving && !editing}
                        loadingText="Saving"
                        onClick={() =>
                            save(Object.fromEntries(changed.map((question) => [question, draftOf(question)])))
                        }
                    >
                        Save
                    </Button>
                </div>
            )}
            <Dialog
                open={!roomy && sheet !== null}
                locked={saving}
                onClose={() => {
                    if (sheet) forget([sheet]);
                    setSheet(null);
                }}
                title={sheet && questions[sheet].ask}
            >
                {sheet && (
                    <div className="@container grid gap-4">
                        {flow(sheet)}
                        <FormAlert messages={[editing ? null : errors.visitors]} />
                        <div className="action-bar flex items-center justify-end gap-2">
                            <Button
                                variant="default"
                                disabled={saving}
                                onClick={() => {
                                    forget([sheet]);
                                    setSheet(null);
                                }}
                            >
                                {manage ? 'Cancel' : 'Close'}
                            </Button>
                            {manage && (
                                <Button
                                    variant="primary"
                                    disabled={!changed.includes(sheet) || !isWhole(draftOf(sheet))}
                                    loading={saving && !editing}
                                    loadingText="Saving"
                                    onClick={() => save({ [sheet]: draftOf(sheet) }, () => setSheet(null))}
                                >
                                    Save
                                </Button>
                            )}
                        </div>
                    </div>
                )}
            </Dialog>
            <PageEditor
                question={editing}
                server={server.id}
                address={visitorAddress(server, editing ?? 'domain')}
                page={editing && draftOf(editing).page}
                same={editing !== null && sharesPage(editing)}
                saving={saving}
                errors={editing ? { ...errorsOf(errors, editing), visitors: errors.visitors } : {}}
                onClose={() => {
                    setEditing(null);
                    setErrors({});
                }}
                onSave={(page, same) => editing && savePage(editing, page, same)}
            />
        </Card>
    );
}

function When({ waiting, changed, blocked }: { waiting: boolean; changed: boolean; blocked: boolean }) {
    if (blocked) return null;
    const Mark = waiting && !changed ? Clock : Eye;
    return (
        <span className="flex shrink-0 items-center gap-1.5 text-[12px] leading-4 whitespace-nowrap text-fg-muted">
            <Mark size={14} aria-hidden="true" />
            {changed ? 'Seen after you save' : waiting ? 'Seen in a few minutes' : 'Seen now'}
        </span>
    );
}

/** One question on a phone. It opens a sheet with room for the picture and the answers. */
function Row({
    question,
    draft,
    visitors,
    onOpen,
}: {
    question: VisitorQuestion;
    draft: AnswerDraft;
    visitors: ServerVisitors;
    onOpen: () => void;
}) {
    if (visitors[question]?.answer === 'unknown') {
        return <p className="px-4 py-3 text-ui">{questions[question].ask} · Unknown</p>;
    }
    const said: Record<NonNullable<AnswerDraft['answer']>, ReactNode> = {
        page: draft.page ? 'Your own page' : 'Short page',
        site: `Shows ${visitors.sites.find(({ id }) => id === draft.site)?.name ?? 'a site'}`,
        send: `Goes to ${draft.to}`,
        nothing: 'No answer',
    };
    return (
        <button
            type="button"
            aria-haspopup="dialog"
            onClick={onOpen}
            className="focus-inset flex w-full items-center gap-3.5 py-3 pr-3.5 pl-4 text-left transition-colors duration-[120ms] active:bg-hover"
        >
            <AnswerPicture answer={draft.answer ?? 'nothing'} className="h-10 w-[60px]" />
            <span className="min-w-0 flex-1">
                <span className="block text-[12px] leading-4 text-fg-muted">{questions[question].ask}</span>
                <span className="-my-1 block truncate py-1 text-[14px] leading-5 font-medium text-fg">
                    {draft.answer ? said[draft.answer] : 'Not chosen yet'}
                </span>
                {!visitors.refusal && visitors[question]?.waiting && draft.answer && (
                    <span className="block text-[12px] leading-4 text-fg-muted">Seen in a few minutes</span>
                )}
            </span>
            <ChevronRight size={16} aria-hidden="true" className="shrink-0 text-fg-subtle" />
        </button>
    );
}
