! Copyright 2026 WHP contributors
! SPDX-License-Identifier: Apache-2.0
program duration_reference
    use, intrinsic :: iso_fortran_env, only: input_unit, output_unit, iostat_end
    implicit none
    ! A signed 128-bit integer covers every unsigned 64-bit input and all
    ! intermediate nanosecond calculations. This is a test-only requirement.
    integer, parameter :: wide = selected_int_kind(38)
    integer(wide), parameter :: max_u64 = 18446744073709551615_wide
    integer(wide), parameter :: billion = 1000000000_wide
    integer(wide) :: seconds, nanos, count, whole, fraction
    integer :: status

    do
        seconds = -1_wide
        nanos = -1_wide
        count = -1_wide
        read(input_unit, *, iostat=status) seconds, nanos, count
        if (status == iostat_end) exit
        if (status /= 0) stop 1
        if (seconds < 0 .or. seconds > max_u64 .or. &
            nanos < 0 .or. nanos >= billion .or. &
            count < 0 .or. count > max_u64) stop 2
        whole = 0_wide
        fraction = 0_wide
        if (count /= 0) then
            whole = seconds / count
            fraction = (mod(seconds, count) * billion + nanos) / count
        end if
        write(output_unit, '(I0,1X,I0)', iostat=status) whole, fraction
        if (status /= 0) stop 3
    end do
end program duration_reference
