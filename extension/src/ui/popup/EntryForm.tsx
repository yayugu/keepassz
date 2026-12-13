import { useState } from "preact/hooks";
import { sendBg } from "../../shared/browser-api";
import { DEFAULT_GENERATOR_OPTIONS, type EntryDetail, type GroupNode } from "../../shared/types";
import { IconEye, IconEyeOff, IconKey, IconStar } from "../components/Icons";

interface Props {
  initial?: EntryDetail | null;
  defaultTitle: string;
  defaultUrl: string;
  groups: GroupNode[];
  onSaved: (uuid: string) => void;
  onCancel: () => void;
}

function flattenGroups(nodes: GroupNode[], depth = 0): Array<{ uuid: string; label: string }> {
  const out: Array<{ uuid: string; label: string }> = [];
  for (const n of nodes) {
    out.push({ uuid: n.uuid, label: `${"  ".repeat(depth)}${n.name}` });
    if (n.children?.length) {
      out.push(...flattenGroups(n.children, depth + 1));
    }
  }
  return out;
}

export function EntryForm({ initial, defaultTitle, defaultUrl, groups, onSaved, onCancel }: Props) {
  const isEdit = Boolean(initial);
  const [title, setTitle] = useState(initial?.title ?? defaultTitle);
  const [username, setUsername] = useState(initial?.username ?? "");
  const [password, setPassword] = useState(initial?.password ?? "");
  const [url, setUrl] = useState(initial?.url ?? defaultUrl);
  const [notes, setNotes] = useState(initial?.notes ?? "");
  const [favorite, setFavorite] = useState(initial?.favorite ?? false);
  const [groupUuid, setGroupUuid] = useState(initial?.groupUuid ?? "");
  const [showPw, setShowPw] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");

  const flatGroups = flattenGroups(groups);

  const handleSubmit = async (e: Event) => {
    e.preventDefault();
    setSaving(true);
    setError("");
    try {
      const res = await sendBg<{ uuid: string; saved: boolean; error?: string }>({
        type: "save-entry",
        uuid: initial?.uuid,
        title: title.trim() || defaultTitle || "Login",
        username,
        password,
        url,
        notes,
        groupUuid: groupUuid || undefined,
        favorite,
      });
      if (res.error) throw new Error(res.error);
      onSaved(res.uuid || initial?.uuid || "");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  const quickGenerate = async () => {
    const res = await sendBg<{ password: string }>({
      type: "generate-password",
      options: DEFAULT_GENERATOR_OPTIONS,
    });
    if (res.password) {
      setPassword(res.password);
      setShowPw(true);
    }
  };

  return (
    <form onSubmit={handleSubmit} style={{ display: "flex", flexDirection: "column", gap: "8px" }}>
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
        <span style={{ fontWeight: 600, fontSize: "15px" }}>
          {isEdit ? "Edit Item" : "New Login"}
        </span>
        <button
          type="button"
          class="kpz-icon-btn"
          style={{ color: favorite ? "var(--kpz-warning)" : undefined }}
          title="Toggle favorite"
          onClick={() => setFavorite((f) => !f)}
        >
          <IconStar size={15} filled={favorite} />
        </button>
      </div>

      {error && (
        <div
          style={{
            padding: "6px 8px",
            borderRadius: "7px",
            background: "var(--kpz-danger-soft)",
            color: "var(--kpz-danger)",
            fontSize: "12px",
          }}
        >
          {error}
        </div>
      )}

      <label style={{ display: "flex", flexDirection: "column", gap: "3px" }}>
        <span class="kpz-field-label">Title</span>
        <input
          type="text"
          class="kpz-input"
          value={title}
          onInput={(e) => setTitle((e.target as HTMLInputElement).value)}
          required
        />
      </label>

      <label style={{ display: "flex", flexDirection: "column", gap: "3px" }}>
        <span class="kpz-field-label">Username</span>
        <input
          type="text"
          class="kpz-input kpz-disambig"
          value={username}
          onInput={(e) => setUsername((e.target as HTMLInputElement).value)}
        />
      </label>

      <label style={{ display: "flex", flexDirection: "column", gap: "3px" }}>
        <span class="kpz-field-label">Password</span>
        <div style={{ display: "flex", gap: "4px" }}>
          <input
            type={showPw ? "text" : "password"}
            class="kpz-input kpz-mono"
            placeholder={isEdit ? "(unchanged if left blank)" : ""}
            value={password}
            onInput={(e) => setPassword((e.target as HTMLInputElement).value)}
          />
          <button
            type="button"
            class="kpz-btn"
            style={{ padding: "0 8px" }}
            onClick={() => setShowPw((v) => !v)}
            title="Show/Hide"
          >
            {showPw ? <IconEyeOff size={14} /> : <IconEye size={14} />}
          </button>
          <button
            type="button"
            class="kpz-btn"
            style={{ padding: "0 8px" }}
            onClick={() => void quickGenerate()}
            title="Generate strong password"
          >
            <IconKey size={14} />
          </button>
        </div>
      </label>

      <label style={{ display: "flex", flexDirection: "column", gap: "3px" }}>
        <span class="kpz-field-label">Website</span>
        <input
          type="text"
          class="kpz-input"
          value={url}
          onInput={(e) => setUrl((e.target as HTMLInputElement).value)}
        />
      </label>

      {flatGroups.length > 0 && (
        <label style={{ display: "flex", flexDirection: "column", gap: "3px" }}>
          <span class="kpz-field-label">Group</span>
          <select
            class="kpz-select"
            value={groupUuid}
            onChange={(e) => setGroupUuid((e.target as HTMLSelectElement).value)}
          >
            <option value="">(Default)</option>
            {flatGroups.map((g) => (
              <option key={g.uuid} value={g.uuid}>
                {g.label}
              </option>
            ))}
          </select>
        </label>
      )}

      <label style={{ display: "flex", flexDirection: "column", gap: "3px" }}>
        <span class="kpz-field-label">Notes</span>
        <textarea
          class="kpz-textarea"
          rows={2}
          value={notes}
          onInput={(e) => setNotes((e.target as HTMLTextAreaElement).value)}
        />
      </label>

      <div style={{ display: "flex", gap: "6px", marginTop: "4px" }}>
        <button type="submit" class="kpz-btn kpz-btn-primary" style={{ flex: 1 }} disabled={saving}>
          {saving ? "Saving…" : isEdit ? "Save Changes" : "Create Item"}
        </button>
        <button type="button" class="kpz-btn" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}
