export type Provider = "outlook" | "gmail";

export type MailRule =
  | { kind: "all" }
  | { kind: "sender"; value: string }
  | { kind: "domain"; value: string }
  | { kind: "subject"; value: string }
  | { kind: "off" };

export type MailState = {
  file: string;
  provider: Provider;
  address: string;
  bindingId: string;
  refresh: string;
  rule: MailRule;
  since: string;
  cursor: string;
  page?: string;
  recovering?: boolean;
  expired?: boolean;
};
