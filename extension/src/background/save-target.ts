interface Login {
  uuid: string;
  login: string;
  password: string;
}

/** Only suggest an overwrite when the account is identifiable. A single
 * saved login isn't evidence that a password-only form belongs to it. */
export function saveTarget<T extends Login>(entries: T[], username: string, password: string, filledUuid?: string) {
  const matches = username
    ? entries.filter((e) => e.login.toLowerCase() === username.toLowerCase())
    : [];
  const filled = (username ? matches : entries).find((e) => e.uuid === filledUuid);
  const target = filled ?? (matches.length === 1 ? matches[0] : undefined);
  // Identical credentials don't need another save, even for duplicate logins.
  const unchanged = target ? (target.password === password ? target : undefined)
    : (username ? matches : entries).find((e) => e.password === password);
  return { target, unchanged };
}
