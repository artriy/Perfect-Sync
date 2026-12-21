import { runtimeName } from "../lib/gamePath";
import type { Runtime } from "../lib/types";

type RuntimeSelectProps = {
  value: Runtime;
  options?: Runtime[];
  disabled?: boolean;
  onChange: (runtime: Runtime) => void;
};

export function RuntimeSelect({ value, options, disabled, onChange }: RuntimeSelectProps) {
  if (!options || options.length < 2) return null;
  return (
    <label className="group-row flex flex-wrap items-center justify-between gap-x-4 gap-y-2 py-3">
      <span className="text-[16px] leading-6 font-semibold text-ink">Run with</span>
      <select className="control ring-focus min-h-9 min-w-0 max-w-full px-3 py-1.5 disabled:opacity-50" value={value} disabled={disabled}
        onChange={(event) => onChange(event.target.value as Runtime)}>
        {options.map((runtime) => <option className="bg-control" key={runtime} value={runtime}>{runtimeName(runtime)}</option>)}
      </select>
    </label>
  );
}
