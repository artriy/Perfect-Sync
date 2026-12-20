interface ToggleProps {
  on: boolean;
  onChange: () => void;
  disabled?: boolean;
  label: string;
}

export function Toggle({ on, onChange, disabled, label }: ToggleProps) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      title={label}
      disabled={disabled}
      onClick={(event) => {
        const selected = on ? event.currentTarget.lastElementChild : event.currentTarget.firstElementChild;
        if (event.target !== selected) onChange();
      }}
      onKeyDown={(event) => {
        if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
        event.preventDefault();
        if ((event.key === "ArrowRight") !== on) onChange();
      }}
      className="native-toggle segment ring-focus shrink-0 text-[16px] disabled:opacity-50"
    >
      <span aria-hidden="true">Off</span>
      <span aria-hidden="true">On</span>
    </button>
  );
}
