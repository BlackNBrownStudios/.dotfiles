# kept.jq -- the one definition of a session row held open on the human's word: `manual`, set by the
# human as a label or by putting the session in manual (investigate-only) permission mode, or `stay`,
# set by a session on the human's order to stay open (wind-down step 0, the coordinate skill).
# fleet-shepherd (KEPT_JQ) sends such a row no nudge and takes none over; fleet-bench samples it as
# held, so its STALLED minutes are not the fleet's stall (ar-5151). Whether it closes is its close
# verdict's (CLOSE_JQ in fleet-sessions), which reads session.KEEP_HAND_OPEN: off, a DONE stay row closes on the idle timer
# although `kept` still skips it for nudges and counts it as held (ar-8242). A def only: callers prepend the file's text to their program.
def kept: .in_manual_mode == true or ((.labels // []) | any(. == "manual" or . == "stay"));
