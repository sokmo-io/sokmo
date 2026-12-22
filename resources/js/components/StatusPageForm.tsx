import { useForm } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Checkbox, CheckboxCard } from '@/components/Checkbox';
import { Field, Select, TextInput, ValidationMessage } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { ArrowDown, ArrowUp, X } from '@/components/icons';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { cn } from '@/lib/cn';
import { panelJson } from '@/lib/panelHttp';
import { compact } from '@/lib/validate';
import type { StatusSiteChoice, StatusSiteOption } from '@/types/models';

export interface StatusPageFields {
    name: string;
    slug: string;
    indexable: boolean;
    sites: StatusSiteChoice[];
}

const SLUG = /^[a-z0-9]+(-[a-z0-9]+)*$/;

interface StatusPageFormProps {
    /** Set when the page exists. */
    id?: string;
    published?: boolean;
    initial: StatusPageFields;
    address: string;
    options: StatusSiteOption[];
}

export function StatusPageForm({ id, published = false, initial, address, options }: StatusPageFormProps) {
    const form = useForm<StatusPageFields>(initial);
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;
    const { data } = form;
    const moved = published && data.slug !== initial.slug;

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems = compact<string>({
            name: data.name.trim() ? undefined : 'Give the page a name.',
            slug:
                data.slug.length < 3
                    ? 'Use at least 3 characters.'
                    : SLUG.test(data.slug)
                      ? undefined
                      : 'Use small letters, numbers and single dashes.',
            sites: data.sites.length > 0 ? undefined : 'Choose at least one site.',
            ...Object.fromEntries(
                data.sites.map((site, index) => [
                    `sites.${index}.name`,
                    site.name.trim() ? undefined : 'Give the site a name.',
                ]),
            ),
        });
        form.clearErrors();
        if (Object.keys(problems).length > 0) {
            form.setError(problems as Record<keyof StatusPageFields, string>);
            focusError();
            return;
        }
        const visit = { preserveScroll: true, onError: focusError };
        if (id) form.put(`/status-pages/${id}`, visit);
        else form.post('/status-pages', visit);
    }

    function change<K extends keyof StatusPageFields>(field: K, value: StatusPageFields[K]) {
        form.setData((current) => ({ ...current, [field]: value }));
        const stale = Object.keys(errors).filter((key) => key === field || key.startsWith(`${field}.`));
        if (stale.length > 0) form.clearErrors(...(stale as (keyof StatusPageFields)[]));
    }

    return (
        <div className="@container">
            <div className="grid min-w-0 grid-cols-1 items-start gap-4 @min-[56rem]:grid-cols-[minmax(0,1fr)_minmax(0,26rem)] @min-[56rem]:gap-6">
                <form ref={formRef} onSubmit={submit} noValidate className="flex min-w-0 flex-col gap-3.5">
                    <Card as="section" aria-labelledby="page-title">
                        <CardHeader id="page-title" title="Page" />
                        <div className="flex flex-col gap-4 px-4 pt-1 pb-4">
                            <Field label="Name" hint="The title visitors see." error={errors.name}>
                                {({ id: field, describedBy, invalid }) => (
                                    <TextInput
                                        id={field}
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={data.name}
                                        onChange={(event) => change('name', event.target.value)}
                                        maxLength={80}
                                        placeholder="Acme status"
                                        autoComplete="off"
                                    />
                                )}
                            </Field>
                            <Field
                                label="Address"
                                hint={
                                    moved ? (
                                        <span className="text-attention-fg">
                                            Links to the old address stop working when you save.
                                        </span>
                                    ) : (
                                        <>
                                            <span className="[overflow-wrap:anywhere]">
                                                {address}
                                                <strong className="font-medium text-fg">{data.slug}</strong>
                                            </span>
                                            . A random address is hard to guess. Change it to one people can remember if
                                            you like.
                                        </>
                                    )
                                }
                                error={errors.slug}
                            >
                                {({ id: field, describedBy, invalid }) => (
                                    <TextInput
                                        id={field}
                                        mono
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={data.slug}
                                        onChange={(event) => change('slug', event.target.value.toLowerCase())}
                                        maxLength={64}
                                        autoComplete="off"
                                        autoCapitalize="none"
                                        spellCheck={false}
                                    />
                                )}
                            </Field>
                            <CheckboxCard
                                label="Let search engines list this page"
                                description="Off: Sokmo asks search engines to leave the page out."
                                checked={data.indexable}
                                onCheckedChange={(checked) => change('indexable', checked)}
                            />
                        </div>
                    </Card>

                    <SitesCard
                        sites={data.sites}
                        options={options}
                        errors={errors}
                        onChange={(sites) => change('sites', sites)}
                    />

                    <FormAlert messages={[errors.published]} />
                    <ActionBar cancel={id ? `/status-pages/${id}` : '/status-pages'} busy={form.processing}>
                        <Button type="submit" variant="primary" loading={form.processing} loadingText="Saving…">
                            {id ? 'Save' : 'Create page'}
                        </Button>
                    </ActionBar>
                </form>

                <Preview name={data.name} sites={data.sites} options={options} />
            </div>
        </div>
    );
}

function SitesCard({
    sites,
    options,
    errors,
    onChange,
}: {
    sites: StatusSiteChoice[];
    options: StatusSiteOption[];
    errors: Record<string, string | undefined>;
    onChange: (sites: StatusSiteChoice[]) => void;
}) {
    const [said, setSaid] = useState('');
    const list = useRef<HTMLUListElement>(null);
    const add = useRef<HTMLSelectElement>(null);
    const refocus = useRef<{ id: string; button: 'up' | 'down' } | null>(null);
    const left = options.filter((option) => !sites.some((site) => site.id === option.id));

    // Moving a row takes the focus off its button; at the end of the list the other button takes over.
    useEffect(() => {
        const wanted = refocus.current;
        if (!wanted) return;
        refocus.current = null;
        const row = list.current?.querySelector(`[data-site="${wanted.id}"]`);
        const button =
            row?.querySelector<HTMLButtonElement>(`[data-move="${wanted.button}"]:not(:disabled)`) ??
            row?.querySelector<HTMLButtonElement>('[data-move]:not(:disabled)');
        button?.focus();
    }, [sites]);

    function edit(id: string, changes: Partial<StatusSiteChoice>) {
        onChange(sites.map((site) => (site.id === id ? { ...site, ...changes } : site)));
    }

    function move(index: number, by: -1 | 1) {
        const next = [...sites];
        const [site] = next.splice(index, 1);
        next.splice(index + by, 0, site);
        refocus.current = { id: site.id, button: by < 0 ? 'up' : 'down' };
        setSaid(`${site.name} is now number ${index + by + 1} of ${sites.length}.`);
        onChange(next);
    }

    return (
        <Card as="section" aria-labelledby="sites-title">
            <CardHeader id="sites-title" title="Sites" description="In this order" />
            {sites.length > 0 && (
                <ul ref={list} className="flex flex-col divide-y divide-line-muted">
                    {sites.map((site, index) => {
                        const domain = options.find((option) => option.id === site.id)?.domain;
                        const problem = errors[`sites.${index}.name`];
                        const errorId = `site-${site.id}-error`;
                        return (
                            <li
                                key={site.id}
                                data-site={site.id}
                                className="grid grid-cols-[minmax(0,1fr)_auto] items-end gap-x-3 gap-y-2 px-4 py-3"
                            >
                                <div className="flex min-w-0 flex-col gap-1.5">
                                    <label htmlFor={`site-${site.id}`} className="text-[12.5px] font-medium text-fg">
                                        Public name
                                        <span className="sr-only"> of {domain}</span>
                                    </label>
                                    <TextInput
                                        id={`site-${site.id}`}
                                        value={site.name}
                                        maxLength={60}
                                        autoComplete="off"
                                        aria-invalid={Boolean(problem)}
                                        aria-describedby={problem ? errorId : undefined}
                                        onChange={(event) => edit(site.id, { name: event.target.value })}
                                    />
                                </div>
                                <div className="flex items-center pointer-coarse:gap-1">
                                    <Button
                                        variant="invisible"
                                        icon={ArrowUp}
                                        data-move="up"
                                        disabled={index === 0}
                                        onClick={() => move(index, -1)}
                                        className="px-2!"
                                    >
                                        <span className="sr-only">Move {site.name || domain} up</span>
                                    </Button>
                                    <Button
                                        variant="invisible"
                                        icon={ArrowDown}
                                        data-move="down"
                                        disabled={index === sites.length - 1}
                                        onClick={() => move(index, 1)}
                                        className="px-2!"
                                    >
                                        <span className="sr-only">Move {site.name || domain} down</span>
                                    </Button>
                                    <Button
                                        variant="invisible"
                                        icon={X}
                                        onClick={() => {
                                            setSaid(`Removed ${site.name || domain}.`);
                                            onChange(sites.filter((other) => other.id !== site.id));
                                            requestAnimationFrame(() => add.current?.focus());
                                        }}
                                        className="px-2!"
                                    >
                                        <span className="sr-only">Remove {site.name || domain}</span>
                                    </Button>
                                </div>
                                {problem && (
                                    <div className="col-span-2">
                                        <ValidationMessage id={errorId}>{problem}</ValidationMessage>
                                    </div>
                                )}
                                <label
                                    htmlFor={`domain-${site.id}`}
                                    className="col-span-2 flex min-h-8 cursor-pointer items-center gap-2.5 text-[12.5px] text-fg-2 pointer-coarse:min-h-11"
                                >
                                    <Checkbox
                                        id={`domain-${site.id}`}
                                        checked={site.show_domain}
                                        onCheckedChange={(checked) => edit(site.id, { show_domain: checked })}
                                    />
                                    <span className="min-w-0 [overflow-wrap:anywhere]">
                                        Show the domain <span className="font-mono text-[11.5px]">{domain}</span>
                                    </span>
                                </label>
                            </li>
                        );
                    })}
                </ul>
            )}
            <div className={cn('flex flex-col gap-2 px-4 pb-4', sites.length > 0 && 'border-t border-line-muted pt-3')}>
                {left.length > 0 ? (
                    <Select
                        ref={add}
                        aria-label="Add a site"
                        aria-invalid={Boolean(errors.sites)}
                        aria-describedby={errors.sites ? 'sites-error' : undefined}
                        value=""
                        onChange={(event) => {
                            const option = left.find((site) => site.id === event.target.value);
                            if (!option) return;
                            setSaid(`Added ${option.name}.`);
                            onChange([...sites, { id: option.id, name: option.name, show_domain: false }]);
                        }}
                    >
                        <option value="">Add a site…</option>
                        {left.map((option) => (
                            <option key={option.id} value={option.id}>
                                {option.domain}
                            </option>
                        ))}
                    </Select>
                ) : (
                    <p className="text-[12.5px] text-fg-muted">
                        {options.length > 0 ? 'Every site of this team is on the page.' : 'This team has no sites yet.'}
                    </p>
                )}
                {errors.sites && <ValidationMessage id="sites-error">{errors.sites}</ValidationMessage>}
            </div>
            <p role="status" className="sr-only">
                {said}
            </p>
        </Card>
    );
}

/** The real page from the server, for what the form holds now. */
function Preview({ name, sites, options }: { name: string; sites: StatusSiteChoice[]; options: StatusSiteOption[] }) {
    const frame = useRef<HTMLIFrameElement>(null);
    const [first, setFirst] = useState<string | null>(null);
    const [failed, setFailed] = useState(false);
    const [height, setHeight] = useState(180);
    const draft = JSON.stringify({
        name,
        // A name that is being retyped is empty for a moment.
        sites: sites.map((site) => ({
            ...site,
            name: site.name.trim() || options.find((option) => option.id === site.id)?.name || 'Site',
        })),
    });

    function fit() {
        const body = frame.current?.contentDocument?.body;
        if (body?.scrollHeight) setHeight(body.scrollHeight);
    }

    useEffect(() => {
        let current = true;
        const timer = window.setTimeout(() => {
            panelJson<{ html: string }>({
                method: 'post',
                url: '/status-pages/preview',
                data: JSON.parse(draft) as Record<string, unknown>,
            })
                .then(({ html }) => {
                    if (!current) return;
                    setFailed(false);
                    // Swapping the content keeps the scroll position and does not flash.
                    const shown = frame.current?.contentDocument?.getElementById('status');
                    const next = new DOMParser().parseFromString(html, 'text/html').getElementById('status');
                    if (shown && next) {
                        shown.replaceWith(shown.ownerDocument.importNode(next, true));
                        fit();
                    } else {
                        setFirst(html);
                    }
                })
                .catch(() => current && setFailed(true));
        }, 350);
        return () => {
            current = false;
            window.clearTimeout(timer);
        };
    }, [draft]);

    return (
        <Card
            as="section"
            aria-labelledby="preview-title"
            className="overflow-hidden @min-[56rem]:sticky @min-[56rem]:top-17"
        >
            <CardHeader
                id="preview-title"
                title="Preview"
                description={failed ? 'Couldn’t update the preview' : 'With the real data of your sites'}
            />
            {/* No scripts run in it. Same origin, so the page's own font loads. */}
            <iframe
                ref={frame}
                title="Preview of the status page"
                sandbox="allow-same-origin"
                srcDoc={first ?? ''}
                onLoad={fit}
                style={{ height }}
                className="block max-h-[min(44rem,75vh)] w-full border-t border-line bg-canvas"
            />
        </Card>
    );
}
