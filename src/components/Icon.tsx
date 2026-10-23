interface Props {
  name: string;
  fill?: boolean;
  small?: boolean;
  className?: string;
  style?: React.CSSProperties;
}

/** Material Symbols Rounded glyph, bundled locally. */
export function Icon({ name, fill, small, className = "", style }: Props) {
  return (
    <span className={`ms ${fill ? "fill" : ""} ${small ? "sm" : ""} ${className}`} style={style} aria-hidden="true">
      {name}
    </span>
  );
}
