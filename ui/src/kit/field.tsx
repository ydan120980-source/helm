import {
  createContext,
  forwardRef,
  useContext,
  useId,
  useLayoutEffect,
  useMemo,
  useState,
  type HTMLAttributes,
  type InputHTMLAttributes,
  type LabelHTMLAttributes,
  type Ref,
} from "react";

interface FieldContextValue {
  controlId: string;
  errorId: string;
  invalid: boolean;
  disabled: boolean;
  setControlId: (id: string | undefined) => void;
}

const FieldContext = createContext<FieldContextValue | null>(null);

interface RootProps extends HTMLAttributes<HTMLDivElement> {
  invalid?: boolean;
  disabled?: boolean;
  controlId?: string;
}

const Root = forwardRef<HTMLDivElement, RootProps>(
  ({ invalid = false, disabled = false, controlId: initialControlId, children, ...props }, ref) => {
    const baseId = useId();
    const [dynamicControlId, setControlId] = useState<string | undefined>(undefined);
    const controlId = initialControlId ?? dynamicControlId ?? (baseId + "-control");
    const errorId = baseId + "-error";
    const ctx = useMemo<FieldContextValue>(
      () => ({ controlId, errorId, invalid, disabled, setControlId }),
      [controlId, errorId, invalid, disabled],
    );
    return (
      <FieldContext.Provider value={ctx}>
        <div
          ref={ref}
          data-invalid={invalid ? "" : undefined}
          data-disabled={disabled ? "" : undefined}
          {...props}
        >
          {children}
        </div>
      </FieldContext.Provider>
    );
  },
);
Root.displayName = "Field.Root";

const Label = forwardRef<HTMLLabelElement, LabelHTMLAttributes<HTMLLabelElement>>(
  ({ htmlFor, ...props }, ref) => {
    const ctx = useContext(FieldContext);
    return <label ref={ref} htmlFor={htmlFor ?? ctx?.controlId} {...props} />;
  },
);
Label.displayName = "Field.Label";

const Control = forwardRef<HTMLElement, InputHTMLAttributes<HTMLInputElement>>(
  ({ id, disabled, "aria-invalid": ariaInvalid, "aria-describedby": ariaDescribedBy, ...props }, ref) => {
    const ctx = useContext(FieldContext);
    const setControlId = ctx?.setControlId;
    useLayoutEffect(() => {
      if (id && setControlId) setControlId(id);
    }, [id, setControlId]);
    const isInvalid = ctx?.invalid ?? false;
    const isDisabled = disabled ?? ctx?.disabled ?? false;
    const mergedInvalid = ariaInvalid ?? (isInvalid || undefined);
    const mergedDescribedBy = [isInvalid && ctx ? ctx.errorId : null, ariaDescribedBy]
      .filter(Boolean)
      .join(" ") || undefined;
    return (
      <input
        ref={ref as Ref<HTMLInputElement>}
        {...props}
        id={id ?? ctx?.controlId}
        disabled={isDisabled}
        aria-invalid={mergedInvalid}
        aria-describedby={mergedDescribedBy}
      />
    );
  },
);
Control.displayName = "Field.Control";

interface ErrorProps extends HTMLAttributes<HTMLParagraphElement> {
  match?: boolean;
}

const FieldError = forwardRef<HTMLParagraphElement, ErrorProps>(
  ({ match, id, ...props }, ref) => {
    const ctx = useContext(FieldContext);
    if (match === false) return null;
    return <p ref={ref} id={id ?? ctx?.errorId} {...props} />;
  },
);
FieldError.displayName = "Field.Error";

export const Field = { Root, Label, Control, Error: FieldError };
