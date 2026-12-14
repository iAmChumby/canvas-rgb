/**
 * A label's access-key letter, underlined while Alt is held (#723, AK-25). The letter is the
 * one the control's `data-access-key` names; without Alt the label is plain.
 */
export function Mnemonic({ text, letter }: { text: string; letter: string }) {
  const at = text.toLowerCase().indexOf(letter.toLowerCase());
  if (at < 0) return <>{text}</>;
  return (
    <>
      {text.slice(0, at)}
      <u>{text[at]}</u>
      {text.slice(at + 1)}
    </>
  );
}
