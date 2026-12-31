import type { Fit } from "./fit";

export function FitCounter({ id, fit }: { id: string; fit: Fit }) {
  const { used, limit, name } = fit;
  const over = used - limit;
  return (
    <p id={id} className={over > 0 ? "fit error" : "fit muted"}>
      {over > 0 ? `${over.toLocaleString("en")} too many for ${name}` : name}
      <span>
        {" "}
        {used.toLocaleString("en")} / {limit.toLocaleString("en")}
      </span>
    </p>
  );
}
