export type DropdownValue = string | boolean | null;

export type DropdownOption<T extends DropdownValue> = {
  value: T;
  label: string;
  disabled?: boolean;
  danger?: boolean;
  description?: string;
  group?: string;
};

export type DropdownGroup = { id: string; label: string };
