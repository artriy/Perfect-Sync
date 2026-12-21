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
    <label className="mt-2 flex flex-wrap items-center justify-between gap-2">
      <span className="block text-[17px] leading-6 font-bold text-ink">Run with</span>
      <select className="control ring-focus min-h-9 min-w-0 max-w-full px-3 py-1.5" value={value} disabled={disabled}
        onChange={(event) => onChange(event.target.value as Runtime)}>
        {options.map((runtime) => <option className="bg-control" key={runtime} value={runtime}>{runtimeName(runtime)}</option>)}
      </select>
    </label>
  );
}
