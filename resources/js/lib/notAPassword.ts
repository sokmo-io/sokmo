/** Marks a field for a key or an id, so that password managers neither fill it nor offer to save it. */
export const notAPassword = {
    'data-1p-ignore': true,
    'data-bwignore': true,
    'data-lpignore': 'true',
    'data-form-type': 'other',
    'data-protonpass-ignore': 'true',
} as const;
