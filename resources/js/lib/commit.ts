/** The title of a commit: the first line of its message. The rest belongs in a tooltip or on GitHub. */
export const firstLine = (message: string | null | undefined) => (message ?? '').trim().split('\n', 1)[0].trim();
