/** GitHub logins: letters, digits and single hyphens inside, at most 39 characters. */
const LOGIN = /^[a-z0-9](?:-?[a-z0-9])*$/i;

/** The name that somebody typed, or the one in an address of GitHub that they pasted. */
export function accountName(typed: string): string {
    return typed
        .trim()
        .replace(/^(?:https?:\/\/)?(?:www\.)?github\.com\/(?:orgs\/|organizations\/)?/i, '')
        .replace(/^@/, '')
        .replace(/[/?#].*$/, '');
}

/** What is wrong with the name of an organization, or null. */
export function accountProblem(name: string): string | null {
    if (name === '') return 'Enter the name of the organization.';
    if (name.length > 39 || !LOGIN.test(name)) {
        return 'That isn’t a GitHub organization name. Use letters, digits and single hyphens.';
    }
    return null;
}

/** Where GitHub registers the app: for an organization, or for the person's own account. */
export function registerAddress(registerUrl: string, organization: string | null): string {
    const url = new URL(registerUrl);
    url.pathname = organization
        ? `/organizations/${encodeURIComponent(organization)}/settings/apps/new`
        : '/settings/apps/new';
    return url.href;
}
