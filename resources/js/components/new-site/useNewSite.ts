import { useForm, usePage } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

import { temporaryAddress, type Repository } from '@/components/SiteSource';
import type { SiteSettingsValue } from '@/components/SiteSettingsFields';
import { checkUserName, suggestUser } from '@/components/SiteUser';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { buildRefusal, buildWarning, suggestedPlace } from '@/lib/build';
import { anyPhp, atAGlance, changedWithBranch, findings, healthPath, lookedFor } from '@/lib/findings';
import {
    binaryFromRepository,
    checkSite,
    checkSiteName,
    isReady,
    slugify,
    suggestSiteName,
    takenSiteNames,
    type SiteAnswers,
    type SiteField,
    type SiteForm,
} from '@/lib/newSite';
import { databaseFor } from '@/lib/newSiteDatabase';
import { redisFor } from '@/lib/newSiteRedis';
import { domainFrom } from '@/lib/validate';
import type { PublicId, ServerOption } from '@/types/models';
import type { SiteCreatePageProps } from '@/types/pages';
import { useBranchChanges } from './useBranchChanges';
import { useOpened } from './useOpened';
import { useRepositoryReading } from './useRepositoryReading';
import { useSilence } from './useSilence';
import { useStart, type Start } from './useStart';

const nothingChosen = {
    runtime: null,
    binary_name: '',
    php_version: null,
    health_path: null,
    builds_on: null,
    redis: null,
};

function firstValues(start: Start, projects: Array<{ id: PublicId }>): SiteForm {
    return {
        ...nothingChosen,
        ...start.databaseOn(start.server_id),
        database_kind: null,
        database_version: null,
        server_id: start.server_id,
        project_id: projects.find((project) => project.id === start.project)?.id ?? null,
        user_name: null,
        database_user: null,
        share_with: null,
        name: null,
        domain: start.domain,
        repository: '',
        branch: '',
        port: '',
        aliases: [],
        www_redirect: false,
        workers: 1,
        queues: [],
    };
}

/** The form of a new site: what a person said, what Sokmo suggests for the rest, and what is sent. */
export function useNewSite(props: SiteCreatePageProps) {
    const { php: phpDefaults, new_programs, reserved_names } = props;
    const { projects = [] } = usePage().props;
    const showProject = projects.length > 1;
    const start = useStart(props);
    const form = useForm<SiteForm>(firstValues(start, projects));
    const { repository, branch, server_id } = form.data;
    const errors = form.errors as Record<string, string | undefined>;
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const opened = useOpened(errors);
    /** The address follows the name and the server until a person types another one. */
    const [onTemporary, setOnTemporary] = useState(false);
    const [runtimeTouched, setRuntimeTouched] = useState(false);
    const [binaryTouched, setBinaryTouched] = useState(false);

    const reading = useRepositoryReading(repository, branch);
    const { source, project, folder, waiting, byHand } = reading;
    const runtime = runtimeTouched ? form.data.runtime : reading.runtime;
    const suggestedBinary = source.data?.binary ?? binaryFromRepository(repository);
    const binary_name = binaryTouched ? form.data.binary_name : suggestedBinary;

    const server = start.ready.find((server) => server.id === server_id);
    const database_servers = start.hostsFor(server_id);
    const host = database_servers.find((db) => db.id === form.data.database_server_id && isReady(db));
    const silence = useSilence(props, start, form, server);
    // Until a person picks one, a site goes where its server is.
    const project_id = form.data.project_id ?? server?.project_id ?? '';

    const taken = takenSiteNames(server, props);
    const draft = form.data.name ?? suggestSiteName((folder ?? repository).split('/').at(-1) ?? '', taken);
    const name = slugify(draft);
    const nameError = checkSiteName(name, taken);
    const user_name =
        form.data.share_with === null
            ? (form.data.user_name ?? suggestUser(name, server?.taken_names ?? [], reserved_names))
            : null;
    // Only for a name that a person typed: the suggestion is always free.
    const userError =
        form.data.share_with === null && form.data.user_name
            ? checkUserName(form.data.user_name, server?.taken_names ?? [], reserved_names)
            : undefined;
    const temporary = server?.ip_address && name ? temporaryAddress(name, server.ip_address) : null;
    const domain = onTemporary ? (temporary ?? '') : form.data.domain;

    const php = runtime === 'php' ? (project?.php ?? anyPhp(phpDefaults)) : null;
    const php_version = php && (form.data.php_version ?? php.suggested);
    const phpRefused =
        php?.suggested && php.choices.some((choice) => choice.version === php_version && !choice.allowed);
    const health_path = form.data.health_path ?? healthPath(project);

    const refusal = buildRefusal(source.data, server);
    const suggestedBuild = suggestedPlace(source.data, server);
    /** Only a PHP site has the choice. */
    const chosenBuild = php && source.data?.server_build ? (form.data.builds_on ?? suggestedBuild) : null;
    const builds_on = refusal && chosenBuild ? 'github' : chosenBuild;
    const onServer = builds_on === 'server';

    const database = databaseFor({
        data: form.data,
        name,
        project,
        runtime,
        server,
        host,
        database_servers,
        silentHosts: silence.silentHosts,
        newPrograms: new_programs,
        reserved: reserved_names,
    });
    const redisOn = (one?: ServerOption) => redisFor({ wish: form.data.redis, project, runtime, server: one });
    const redis = redisOn(server);
    const values = {
        ...form.data,
        database_kind: database.kind,
        database_version: database.version,
        name,
        domain: domainFrom(domain),
        runtime,
        binary_name,
        php_version,
        health_path,
        // Null: Sokmo picks the name when it makes the site, because somebody may have taken this one by then.
        user_name: form.data.share_with === null ? form.data.user_name : null,
        database_user: database.hasUser ? form.data.database_user : null,
    };

    const found = source.data ? findings(source.data, onServer) : [];
    /** Nothing here can become a site, so the rest of the form waits. */
    const stopped =
        !waiting &&
        !byHand &&
        !!project &&
        (found.length
            ? !!folder && source.data?.workflow === false
            : lookedFor(project).every((one) => one.state !== 'unread'));
    const branchChanges = useBranchChanges(
        source.data && project?.kind.value
            ? {
                  app: atAGlance(project).name,
                  program: reading.runtime === 'php' ? null : suggestedBinary,
                  php: project.php?.suggested ?? null,
                  health: healthPath(project),
              }
            : null,
        { place: reading.place, branch, folder },
    );
    const { last } = branchChanges;
    const changes = last?.before
        ? changedWithBranch(last.before, last.now, {
              app: runtimeTouched,
              program: binaryTouched,
              php: form.data.php_version !== null,
              health: form.data.health_path !== null,
          })
        : [];

    /** Sets a value, and re-checks the field if it is already showing an error. */
    function set<K extends SiteField>(field: K, value: SiteForm[K]) {
        form.setData((data) => ({ ...data, [field]: value }));
        if (form.errors[field]) {
            const message = checkSite({ ...values, [field]: value } as SiteAnswers, server, reserved_names)[field];
            if (message) {
                form.setError(field, message);
            } else {
                form.clearErrors(field);
            }
        }
    }

    function changeSettings(next: SiteSettingsValue) {
        const changed = (Object.keys(next) as Array<keyof SiteSettingsValue>).filter(
            (key) => JSON.stringify(next[key]) !== JSON.stringify(form.data[key]),
        );
        const stale = Object.keys(errors).filter((key) =>
            changed.some((field) => key === field || key.startsWith(`${field}.`)),
        );
        if (stale.length > 0) {
            form.clearErrors(...(stale as Array<keyof SiteForm>));
        }
        form.setData((data) => ({ ...data, ...next }));
    }

    function setAddress(next: string) {
        setOnTemporary(next !== '' && next === temporary);
        set('domain', next);
    }

    function chooseRepository(repo: Repository) {
        opened.startAgain();
        reading.startAgain();
        branchChanges.forget();
        setRuntimeTouched(false);
        setBinaryTouched(false);
        form.clearErrors('name', 'repository', 'branch', 'runtime', 'binary_name');
        form.setData((data) => ({
            ...data,
            ...nothingChosen,
            name: null,
            repository: repo.full_name,
            branch: repo.default_branch,
        }));
    }

    /** Another folder is another app, so nothing that was said about the last one stays. */
    function chooseFolder(next: string) {
        reading.chooseFolder(next);
        opened.closeAnswers();
        setRuntimeTouched(false);
        setBinaryTouched(false);
        form.clearErrors('runtime', 'binary_name', 'php_version', 'health_path');
        form.setData((data) => ({ ...data, ...nothingChosen }));
    }

    function showErrors(problems: Record<string, string | undefined>) {
        opened.showErrors(problems);
        focusError();
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        if (!reading.hasBranch || waiting || stopped || form.processing) return;
        const problems = checkSite(values, server, reserved_names);
        if (phpRefused) problems.php_version = `Your app does not accept PHP ${php_version} on this branch.`;
        if (problems.database_kind && database.silence) problems.database_kind = database.silence;
        if (nameError) problems.name = nameError;
        if (database.user !== null) {
            const problem = checkUserName(database.user, database.takenNames, reserved_names);
            if (problem) problems.database_user = problem;
        }
        if (Object.keys(problems).length > 0) {
            form.clearErrors();
            form.setError(problems as Record<SiteField, string>);
            showErrors(problems);
            return;
        }
        form.transform(({ port, ...rest }) => ({
            ...rest,
            name,
            domain: values.domain,
            runtime,
            binary_name: php ? undefined : binary_name,
            user_name: values.user_name,
            database_user: values.database_user,
            health_path,
            database: database.kind === 'sqlite' ? 'file' : database.place,
            database_server_id:
                database.kind !== 'sqlite' && database.place === 'server' ? rest.database_server_id : null,
            database_kind: database.kind ?? undefined,
            database_version: database.version ?? undefined,
            project_id: showProject && project_id ? project_id : undefined,
            ...(port === '' || php ? {} : { port }),
            php_version: php_version ?? undefined,
            builds_on: builds_on ?? undefined,
            redis: redis.sent,
        }));
        form.post('/sites', { onError: showErrors });
    }

    return {
        start,
        silence,
        redis,
        redisOn,
        projects,
        showProject,
        form,
        formRef,
        errors,
        set,
        changeSettings,
        submit,
        opened,
        reading,
        chooseRepository,
        chooseFolder,
        found,
        stopped,
        changes,
        runtime,
        ownRuntime: runtimeTouched && runtime !== reading.runtime,
        chooseRuntime: (value: SiteForm['runtime']) => {
            setRuntimeTouched(true);
            set('runtime', value);
        },
        binary_name,
        binaryTouched,
        nameBinary: (value: string) => {
            setBinaryTouched(true);
            set('binary_name', value);
        },
        php,
        php_version,
        phpRefused,
        health_path,
        server,
        project_id,
        draft,
        name,
        nameError,
        user_name,
        userError,
        temporary,
        onTemporary,
        domain,
        /** The address as it is sent. */
        address: values.domain,
        setAddress,
        builds_on,
        onServer,
        refusal,
        buildWarning: buildWarning(source.data, server),
        suggestedBuild,
        database_servers,
        host,
        database,
        /** Its logo. */
        app: runtime === 'php' ? 'laravel' : (runtime ?? 'app'),
    };
}

export type NewSite = ReturnType<typeof useNewSite>;
