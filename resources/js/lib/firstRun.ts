import { formatChoice } from '@/lib/format';
import type { FirstRun, FirstRunKey, FirstRunStep } from '@/types/shared';

export interface StepCopy {
    label: string;
    detail: string;
    /** The button or link; none when there is nothing to open. */
    action?: string;
}

const LOOK = 'See what went wrong';

function serverCopy({ state, started, name = '', href, runs_panel }: FirstRunStep): StepCopy {
    if (href === '/sites/create') {
        return {
            label: 'Choose where your website runs',
            detail: 'The same server as Sokmo, or a different one.',
            action: 'Choose a server',
        };
    }

    return {
        label: runs_panel ? 'Choose a server' : 'Add a server',
        ...(state === 'done'
            ? { detail: `${name} is ready.` }
            : state === 'running'
              ? {
                    detail: runs_panel
                        ? 'Sokmo is preparing this server.'
                        : `${name} is being set up. This takes a few minutes.`,
                    action: 'Watch the setup',
                }
              : state === 'failed'
                ? { detail: `${name} needs a look. Its page says what is wrong.`, action: LOOK }
                : started
                  ? {
                        detail: 'Your server waits for you to finish connecting it.',
                        action: 'Finish connecting',
                    }
                  : {
                        detail: 'Connect a machine you have, or let Sokmo create a DigitalOcean droplet.',
                        action: 'Add a server',
                    }),
    };
}

/** What a step says in its state. */
export function stepCopy(step: FirstRunStep, run: FirstRun): StepCopy {
    const { key, state, started, name = '' } = step;
    const stateOf = (other: FirstRunKey) => run.steps.find((step) => step.key === other)?.state;
    switch (key) {
        case 'security':
            return {
                label: 'Secure your account',
                detail:
                    state === 'done'
                        ? 'Your sign-in has a second factor.'
                        : 'Add a passkey or an authenticator app, so a stolen password is not enough.',
                action: 'Secure your account',
            };
        case 'server':
            return serverCopy(step);
        case 'github':
            return {
                label: 'Connect GitHub',
                ...(state === 'done'
                    ? { detail: 'Sokmo can reach the repositories you chose.' }
                    : started
                      ? {
                            detail: 'The app is ready. Now choose the repositories you deploy.',
                            action: 'Choose repositories',
                        }
                      : { detail: 'Choose the repositories Sokmo may deploy.', action: 'Connect GitHub' }),
            };
        case 'site': {
            if (started) {
                return {
                    label: 'Finish site setup',
                    detail: `Run setup again so ${name} can use its database.`,
                    action: 'Open the site',
                };
            }
            const server = stateOf('server');
            const serverComes = server === 'done' || server === 'running';
            return {
                label: 'Create your first site',
                ...(state === 'done'
                    ? { detail: `${name} is set up.` }
                    : state === 'running'
                      ? {
                            detail:
                                server === 'done'
                                    ? `${name} is being set up.`
                                    : `${name} is saved. Its setup starts when the server is ready.`,
                            action: 'Open the site',
                        }
                      : state === 'failed'
                        ? { detail: `Setting up ${name} failed. Its page says why.`, action: LOOK }
                        : state === 'blocked'
                          ? {
                                detail: name
                                    ? `${name} is saved and waits for its server.`
                                    : serverComes
                                      ? 'Needs GitHub first.'
                                      : stateOf('github') === 'done'
                                        ? 'Needs a server first.'
                                        : 'Needs a server and GitHub first.',
                            }
                          : { detail: 'Pick a repository and a domain.', action: 'Create a site' }),
            };
        }
        case 'deploy':
            return {
                label: 'Ship your first deploy',
                ...(state === 'running'
                    ? { detail: `${name} is deploying.`, action: 'Watch the deploy' }
                    : state === 'failed'
                      ? { detail: `The last deploy of ${name} did not go live.`, action: LOOK }
                      : state === 'blocked'
                        ? { detail: 'Comes after the site. Later, every push deploys by itself.' }
                        : {
                              detail: `Open ${name} to see what its first deploy needs.`,
                              action: 'Deploy now',
                          }),
            };
        case 'notifications':
            return {
                label: 'Get alerts',
                detail:
                    state === 'done'
                        ? 'You added a channel.'
                        : 'Get a message in your chat when a site or server goes down.',
                action: 'Add a channel',
            };
        case 'storage':
            return {
                label: 'Connect storage',
                ...(state === 'done'
                    ? { detail: 'A bucket is connected.' }
                    : state === 'failed'
                      ? { detail: 'The last test of your bucket failed.', action: LOOK }
                      : {
                            detail: 'Copies of your databases go to a bucket, off the server.',
                            action: 'Connect a bucket',
                        }),
            };
    }
}

/**
 * The step an empty page points to. Securing the account blocks nothing, so it only leads on the
 * overview. While everything is in Sokmo's hands, the step it works on.
 */
export function buildStep(run: FirstRun): FirstRunStep | undefined {
    const steps = run.steps.filter((step) => !step.optional && step.key !== 'security');
    return (
        steps.find((step) => step.state === 'todo' || step.state === 'failed') ??
        steps.find((step) => step.state === 'running')
    );
}

/** "Add a server first: connect a machine you have, …", for a page that needs the step before it. */
export function stepFirst(step: FirstRunStep, run: FirstRun): string {
    const { detail, action } = stepCopy(step, run);
    if (step.state !== 'todo' || step.started || step.key === 'deploy') return detail;
    return `${action} first: ${midSentence(step, detail)}`;
}

/** The detail after a colon. Only a step to do starts with a plain word; others may start with a name. */
export function midSentence({ state }: FirstRunStep, detail: string): string {
    return state === 'todo' ? detail[0].toLowerCase() + detail.slice(1) : detail;
}

/** "Dana Reyes or Alex Kim", or the roles when nobody is named. */
export function whoCan(managers: string[] | undefined): string {
    if (!managers?.length) return 'an owner or admin';
    return formatChoice(managers);
}
