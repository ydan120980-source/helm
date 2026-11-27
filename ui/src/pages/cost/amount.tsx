import { Figure } from "@ui/kit";

// An upper estimate sits in a separate, quieter span.
// Input is already formatted by the existing UMD model; no arithmetic here.
export function CostAmount({ text }: { text: string }) {
  const parts = text.match(/^(.*?) (– .*)$/);
  const primary = parts ? parts[1] : text;
  const numeric = /\d/.test(primary);
  const lead = numeric ? <Figure text={primary} size="inherit" /> : <>{primary}</>;
  return parts ?
    <>{lead}
      <span className="font-normal text-muted-foreground">{"\u00a0" + parts[2]}</span>
    </> :
    lead;
}
