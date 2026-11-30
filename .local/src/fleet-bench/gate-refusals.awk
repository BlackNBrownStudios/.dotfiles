# fleet-bench rules_gates: the refusal lines a diff adds, "<file><TAB><line no><TAB><text>" each; -v re=GATE_REFUSE_ERE.
# A refusal line the same diff removes is a moved line (fleet-split moves a tool's functions into
# .local/src/<tool>/lib), marked already at the base: it is waived once per removal.
function trim(x) { gsub(/^[ \t]+|[ \t]+$/, "", x); return x }
/^\+\+\+ b\// { file = substr($0, 7); next }
/^--- / { next }
/^@@/ { match($0, /\+[0-9]+/); n = substr($0, RSTART + 1, RLENGTH - 1) + 0; next }
/^-/ { t = substr($0, 2); if (t !~ /^[[:space:]]*#/ && t ~ re) gone[trim(t)]++; next }
/^\+/ { t = substr($0, 2); if (t !~ /^[[:space:]]*#/ && t ~ re) { k++; kf[k] = file; kn[k] = n; kt[k] = t }; n++ }
END {
  for (i = 1; i <= k; i++) {
    if (gone[trim(kt[i])] > 0) { gone[trim(kt[i])]--; continue }
    printf "%s\t%d\t%s\n", kf[i], kn[i], kt[i]
  }
}
