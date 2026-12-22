import { useForm } from '@inertiajs/react';
import { useRef, useState, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Checkbox } from '@/components/Checkbox';
import { Field, TextInput, ValidationMessage } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { ChevronRight } from '@/components/icons';
import { Segmented } from '@/components/Segmented';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import {
    asChoice,
    defaultLook,
    MOST_SITES,
    sectionsBy,
    usualSections,
    type Sections,
    type SiteSection,
    type StatusPageFields,
} from '@/lib/statusPages';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import { compact } from '@/lib/validate';
import type { StatusSiteOption } from '@/types/models';

import { Frame } from './Frame';
import { Preview } from './Preview';
import { usePreview } from './usePreview';

/** From here on the list gets a search field. */
const MANY = 8;

interface NewPageProps {
    slug: string;
    options: StatusSiteOption[];
    chosen: string[];
}

/** Only what a page cannot do without. The editor opens next, with everything else. */
export function NewPage({ slug, options, chosen: start }: NewPageProps) {
    const first = options.filter((site) => start.includes(site.id));
    const [by, setBy] = useState<Sections>(() => startingSections(first, options));
    const form = useForm<StatusPageFields>({
        name: nameFor(first, options),
        slug,
        indexable: false,
        sites: first.map(asChoice),
        look: defaultLook,
    });
    const [search, setSearch] = useState('');
    /** The name follows the sites until somebody writes one. */
    const [named, setNamed] = useState(false);
    /** The sections somebody opened, or closed, by hand. */
    const [opened, setOpened] = useState<Record<string, boolean>>({});
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const { data, errors } = form;
    const preview = usePreview({ ...data, images: [] }, options);
    const chosen = new Set(data.sites.map((site) => site.id));
    const wanted = search.trim().toLowerCase();
    const found = options.filter((site) =>
        `${site.name} ${site.domain} ${site.project} ${site.server}`.toLowerCase().includes(wanted),
    );
    // What somebody came from stands at the top.
    const begun = (section: SiteSection) => section.sites.some((site) => start.includes(site.id));
    const sections = sectionsBy(by, found).sort((one, other) => Number(begun(other)) - Number(begun(one)));
    const split = sectionsBy(by, options).length > 1;
    const both = (['project', 'server'] as const).every((one) => sectionsBy(one, options).length > 1);
    // A long list starts closed, so a team with many servers sees them all at once.
    const open = (section: SiteSection) =>
        !split || wanted !== '' || (opened[section.id] ?? (options.length <= MANY || begun(section)));
    const all = found.length > 0 && found.every((site) => chosen.has(site.id));

    function choose(ids: string[], on: boolean) {
        const next = new Set(chosen);
        for (const id of ids) {
            if (on) next.add(id);
            else next.delete(id);
        }
        const picked = options.filter((site) => next.has(site.id));
        form.setData((current) => ({
            ...current,
            sites: picked.map(asChoice),
            name: named ? current.name : nameFor(picked, options),
        }));
        form.clearErrors(...(named ? (['sites'] as const) : (['sites', 'name'] as const)));
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems = compact<string>({
            name: data.name.trim() ? undefined : 'Give the page a name.',
            sites:
                data.sites.length === 0
                    ? 'Choose at least one site.'
                    : data.sites.length > MOST_SITES
                      ? `A page can show at most ${MOST_SITES} sites. Choose fewer, or make a page for each product.`
                      : undefined,
        });
        form.clearErrors();
        if (Object.keys(problems).length > 0) {
            form.setError(problems as Record<keyof StatusPageFields, string>);
            focusError();
            return;
        }
        form.post('/status-pages', { preserveScroll: true, onError: focusError });
    }

    return (
        <Frame preview={<Preview html={preview.html} images={[]} failed={preview.failed} />}>
            <Card as="section" aria-label="New page">
                <form ref={formRef} onSubmit={submit} noValidate className="flex min-w-0 flex-col gap-4 p-4">
                    <Field label="Name" hint="The title visitors see." error={errors.name}>
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                id={id}
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                value={data.name}
                                onChange={(event) => {
                                    setNamed(event.target.value !== '');
                                    form.setData('name', event.target.value);
                                    form.clearErrors('name');
                                }}
                                maxLength={80}
                                placeholder="Acme status"
                                autoComplete="off"
                            />
                        )}
                    </Field>

                    <fieldset
                        className="flex min-w-0 flex-col gap-2"
                        aria-describedby={errors.sites ? 'sites-error' : undefined}
                    >
                        <legend className="mb-1.5 text-[12.5px] font-medium text-fg">Sites to show</legend>
                        {both && (
                            <div className="flex">
                                <Segmented
                                    filter={false}
                                    label="Sort the sites into"
                                    value={by}
                                    onChange={setBy}
                                    options={[
                                        { value: 'project', label: 'By project' },
                                        { value: 'server', label: 'By server' },
                                    ]}
                                />
                            </div>
                        )}
                        {options.length > MANY && (
                            <TextInput
                                type="search"
                                aria-label="Search sites"
                                placeholder="Site, domain, project or server"
                                value={search}
                                onChange={(event) => setSearch(event.target.value)}
                            />
                        )}
                        {options.length > 0 ? (
                            <div className="overflow-hidden rounded-md border border-line">
                                <ul className="max-h-[max(18rem,calc(100dvh-30rem))] overflow-y-auto">
                                    {sections.map((section) => {
                                        const shown = open(section);
                                        const count = section.sites.filter((site) => chosen.has(site.id)).length;
                                        return (
                                            <li key={section.id} className="border-line not-first:border-t">
                                                {split && (
                                                    <div className="flex items-stretch bg-sunken">
                                                        <Row
                                                            id={`choose-all-${section.id}`}
                                                            checked={count === section.sites.length}
                                                            indeterminate={count > 0 && count < section.sites.length}
                                                            invalid={Boolean(errors.sites)}
                                                            onChange={(on) =>
                                                                choose(
                                                                    section.sites.map((site) => site.id),
                                                                    on,
                                                                )
                                                            }
                                                            className="min-w-0 flex-1 pr-1"
                                                        >
                                                            <span className="flex min-w-0 flex-1 items-baseline justify-between gap-2">
                                                                <span className="truncate text-[12.5px] font-semibold text-fg">
                                                                    {section.name}
                                                                </span>
                                                                <span className="shrink-0 text-[11.5px] text-fg-muted tabular-nums">
                                                                    {count > 0 && count < section.sites.length
                                                                        ? `${count} of ${section.sites.length}`
                                                                        : plural(section.sites.length, 'site')}
                                                                </span>
                                                            </span>
                                                        </Row>
                                                        <button
                                                            type="button"
                                                            aria-expanded={shown}
                                                            aria-label={`Sites of ${section.name}`}
                                                            disabled={wanted !== ''}
                                                            onClick={() =>
                                                                setOpened((now) => ({ ...now, [section.id]: !shown }))
                                                            }
                                                            className="flex w-9 shrink-0 items-center justify-center text-fg-2 transition-colors duration-[120ms] focus-inset hover:bg-hover disabled:opacity-40 pointer-coarse:w-11"
                                                        >
                                                            <ChevronRight
                                                                size={14}
                                                                aria-hidden="true"
                                                                className={cn('ui-chevron', shown && 'rotate-90')}
                                                            />
                                                        </button>
                                                    </div>
                                                )}
                                                {shown && (
                                                    <ul
                                                        className={cn(
                                                            'divide-y divide-line-muted',
                                                            split && 'border-t border-line-muted',
                                                        )}
                                                    >
                                                        {section.sites.map((site) => (
                                                            <li key={site.id}>
                                                                <Row
                                                                    id={`choose-${site.id}`}
                                                                    checked={chosen.has(site.id)}
                                                                    invalid={Boolean(errors.sites)}
                                                                    onChange={(on) => choose([site.id], on)}
                                                                    className={split ? 'pl-8' : undefined}
                                                                >
                                                                    <span className="flex min-w-0 flex-col">
                                                                        <span className="truncate text-[12.5px] font-medium text-fg">
                                                                            {site.name}
                                                                        </span>
                                                                        <span className="truncate font-mono text-[11.5px] text-fg-muted">
                                                                            {site.domain}
                                                                        </span>
                                                                    </span>
                                                                </Row>
                                                            </li>
                                                        ))}
                                                    </ul>
                                                )}
                                            </li>
                                        );
                                    })}
                                    {found.length === 0 && (
                                        <li className="px-3 py-2.5 text-[12.5px] text-fg-muted">
                                            Nothing has “{search.trim()}” in its name.
                                        </li>
                                    )}
                                </ul>
                            </div>
                        ) : (
                            <p className="text-[12.5px] text-fg-muted">This team has no sites yet.</p>
                        )}
                        {options.length > 1 && (
                            <div className="flex min-h-7 items-center justify-between gap-2 text-[12px] text-fg-muted">
                                <span role="status">
                                    {data.sites.length} of {options.length} chosen
                                    {data.sites.length > MOST_SITES && (
                                        <span className="text-danger-fg">, at most {MOST_SITES}</span>
                                    )}
                                </span>
                                <Button
                                    size="sm"
                                    variant="invisible"
                                    disabled={found.length === 0}
                                    onClick={() =>
                                        choose(
                                            found.map((site) => site.id),
                                            !all,
                                        )
                                    }
                                >
                                    {all ? 'Choose none' : 'Choose all'}
                                </Button>
                            </div>
                        )}
                        {errors.sites && <ValidationMessage id="sites-error">{errors.sites}</ValidationMessage>}
                    </fieldset>

                    <FormAlert messages={[errors.slug]} />
                    <ActionBar cancel="/status-pages" busy={form.processing}>
                        <Button type="submit" variant="primary" loading={form.processing} loadingText="Creating…">
                            Create page
                        </Button>
                    </ActionBar>
                </form>
            </Card>
        </Frame>
    );
}

interface RowProps {
    id: string;
    checked: boolean;
    indeterminate?: boolean;
    invalid: boolean;
    onChange: (on: boolean) => void;
    className?: string;
    children: ReactNode;
}

function Row({ id, checked, indeterminate, invalid, onChange, className, children }: RowProps) {
    return (
        <label
            htmlFor={id}
            className={cn(
                'flex cursor-pointer items-center gap-2.5 px-3 py-2 transition-colors duration-[120ms] hover:bg-hover pointer-coarse:min-h-11',
                className,
            )}
        >
            <Checkbox
                id={id}
                checked={checked}
                indeterminate={indeterminate}
                aria-invalid={invalid}
                onCheckedChange={onChange}
            />
            {children}
        </label>
    );
}

/** Servers for somebody who came from one of the servers of a project. */
function startingSections(first: StatusSiteOption[], options: StatusSiteOption[]): Sections {
    const [server, ...more] = sectionsBy('server', first);
    const whole = options.filter((site) => site.project_id === first[0]?.project_id).length === first.length;
    return server && first.length > 1 && more.length === 0 && !whole ? 'server' : usualSections(options);
}

/**
 * What most people would write: the site for one site, the project for most of its sites. The first
 * project of a team is called Default, which tells visitors nothing.
 */
function nameFor(sites: StatusSiteOption[], options: StatusSiteOption[]): string {
    if (sites.length === 1) return `${sites[0].name} status`;
    const [project, ...others] = sectionsBy('project', sites);
    if (!project || others.length > 0 || project.name === 'Default') return '';
    const all = options.filter((site) => site.project_id === project.id).length;
    return sites.length * 2 > all ? `${project.name} status` : '';
}
