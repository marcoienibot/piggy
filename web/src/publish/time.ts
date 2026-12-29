import { useEffect, useState } from "react";

const formats = new Intl.DateTimeFormat(undefined, {
  weekday: "short",
  day: "numeric",
  month: "short",
  hour: "numeric",
  minute: "2-digit",
});
const formatsWithYear = new Intl.DateTimeFormat(undefined, {
  dateStyle: "medium",
  timeStyle: "short",
});

/** `seconds` are Unix seconds, as everywhere on the wire. */
export function formatTime(seconds: number) {
  const date = new Date(seconds * 1000);
  const isThisYear = date.getFullYear() === new Date().getFullYear();
  return (isThisYear ? formats : formatsWithYear).format(date);
}

export function timeZone() {
  return Intl.DateTimeFormat().resolvedOptions().timeZone.replaceAll("_", " ");
}

/** The value of a `datetime-local` field, which knows no time zone and means the one of the device. */
export function toLocalInput(date: Date) {
  const pad = (value: number) => String(value).padStart(2, "0");
  const day = [date.getFullYear(), pad(date.getMonth() + 1), pad(date.getDate())].join("-");
  return `${day}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export const now = () => Math.floor(Date.now() / 1000);

/** The time in Unix seconds. It goes on while the page is open. */
export function useNow() {
  const [time, setTime] = useState(now);
  useEffect(() => {
    const timer = setInterval(() => setTime(now()), 15_000);
    return () => clearInterval(timer);
  }, []);
  return time;
}
