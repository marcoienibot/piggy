import type { ComponentProps } from "react";
import { useAi } from "./AiProvider";

interface Props extends Omit<ComponentProps<"select">, "value" | "onChange"> {
  /** Like `claude/sonnet`, or empty. */
  value: string;
  onChange: (model: string) => void;
  /** What an empty value means. */
  empty: string;
}

export function ModelSelect({ value, onChange, empty, ...props }: Props) {
  const { status } = useAi();
  const providers = status?.providers.filter(({ models }) => models.length > 0) ?? [];
  const isKnown = providers.some(({ models }) => models.some(({ id }) => id === value));
  return (
    <select {...props} value={value} onChange={(event) => onChange(event.currentTarget.value)}>
      <option value="">{empty}</option>
      {value && !isKnown && <option value={value}>{value} (not available now)</option>}
      {providers.map(({ name, models }) => (
        <optgroup key={name} label={name}>
          {models.map((model) => (
            <option key={model.id} value={model.id}>
              {model.name}
            </option>
          ))}
        </optgroup>
      ))}
    </select>
  );
}

/** The name of a model, with that of its provider. */
export function useModelName(id: string | null | undefined) {
  const { status } = useAi();
  for (const provider of status?.providers ?? []) {
    const model = provider.models.find((model) => model.id === id);
    if (model) {
      return `${provider.name} ${model.name}`;
    }
  }
}
