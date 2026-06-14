DATA lv_result TYPE i.
DATA lv_factor TYPE i.

lv_factor = 2 + 3 * 4.
lv_result = 0.

DO 5 TIMES.
  lv_result = lv_result + sy-index.
ENDDO.

WRITE lv_result.
WRITE lv_factor.
