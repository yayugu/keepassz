interface Login {
  uuid: string;
  login: string;
  password: string;
}

export function saveTarget<T extends Login>(entries: T[], username: string, password: string, filledUuid?: string) {
  const usernameMatches = username
    ? entries.filter((e) => e.login.toLowerCase() === username.toLowerCase())
    : [];
  const candidates = username ? usernameMatches : entries;
  const filledEntry = candidates.find((e) => e.uuid === filledUuid);
  const uniqueUsernameMatch = usernameMatches.length === 1 ? usernameMatches[0] : undefined;
  const target = filledEntry ?? uniqueUsernameMatch;
  const unchanged = target
    ? (target.password === password ? target : undefined)
    : candidates.find((e) => e.password === password);
  return { target, unchanged };
}
