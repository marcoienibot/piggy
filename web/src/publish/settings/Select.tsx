import type { Option } from "./lookups";

export function Select(props: {
  id: string;
  value: string;
  required: boolean;
  options: Option[];
  onChange: (value: string | null) => void;
}) {
  const { id, value, required, options } = props;
  const isKnown = options.some((option) => String(option.value) === value);
  return (
    <select
      id={id}
      value={value}
      onChange={({ currentTarget }) => props.onChange(currentTarget.value || null)}
    >
      {(!required || !value) && <option value="">{required ? "Choose…" : "Not set"}</option>}
      {/* For example a board that was deleted, or one that cannot be looked up now. */}
      {value && !isKnown && <option value={value}>{value}</option>}
      {options.map(({ value, label }) => (
        <option key={value} value={value}>
          {label}
        </option>
      ))}
    </select>
  );
}
